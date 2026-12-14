package main

import (
	"context"
	"errors"
	"fmt"
	"io"
	"log"
	"maps"
	"net"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"sync"
	"time"
)

const drainTimeout = 10 * time.Minute

type worker struct {
	manifest manifest
	address  string
	cmd      *exec.Cmd
	exited   chan struct{}
	requests sync.WaitGroup // Add only while the manager holds the dispatch lock
}

var childTransport = &http.Transport{
	DialContext:  (&net.Dialer{Timeout: 5 * time.Second, KeepAlive: 30 * time.Second}).DialContext,
	MaxIdleConns: 128, MaxIdleConnsPerHost: 32, IdleConnTimeout: 90 * time.Second,
	// The gateway owns the per-request deadline. ReverseProxy propagates
	// cancellation to the worker even while waiting for the first header.
	DisableCompression: true,
}

func startWorker(ctx context.Context, s store, id, version string) (*worker, error) {
	dir := s.path(id, version)
	m, _, err := s.installedManifest(id, version)
	if err != nil {
		return nil, err
	}
	exe := filepath.Join(dir, "plugin")
	if err = verifiedCopy(io.Discard, exe, m.SHA256); err != nil {
		return nil, err
	}
	listener, err := net.ListenTCP("tcp4", &net.TCPAddr{IP: net.IPv4(127, 0, 0, 1)})
	if err != nil {
		return nil, err
	}
	address := listener.Addr().String()
	file, err := listener.File()
	listener.Close()
	if err != nil {
		return nil, err
	}
	cmd := exec.Command(exe)
	cmd.Dir = dir
	cmd.ExtraFiles = []*os.File{file}
	cmd.Env = []string{"AETHER_PLUGIN_LISTEN_FD=3"}
	cmd.Stdout = os.Stderr
	cmd.Stderr = os.Stderr
	err = cmd.Start()
	file.Close()
	if err != nil {
		return nil, err
	}
	w := &worker{manifest: m, address: address, cmd: cmd, exited: make(chan struct{})}
	go func() {
		err := cmd.Wait()
		close(w.exited)
		if err != nil {
			log.Printf("plugin %s@%s exited: %v", id, version, err)
		}
	}()
	probe, cancel := context.WithTimeout(ctx, 10*time.Second)
	defer cancel()
	client := &http.Client{Transport: childTransport, Timeout: 300 * time.Millisecond, CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }}
	for {
		req, err := http.NewRequestWithContext(probe, "GET", "http://"+address+"/healthz", nil)
		if err != nil {
			w.kill()
			return nil, err
		}
		if res, err := client.Do(req); err == nil {
			res.Body.Close()
			if res.StatusCode == http.StatusOK {
				return w, nil
			}
		}
		select {
		case <-w.exited:
			return nil, errors.New("plugin exited before becoming ready")
		case <-probe.Done():
			w.kill()
			return nil, fmt.Errorf("plugin readiness: %w", probe.Err())
		case <-time.After(50 * time.Millisecond):
		}
	}
}

func (w *worker) kill() { _ = w.cmd.Process.Kill(); <-w.exited }
func (w *worker) retire() {
	idle := make(chan struct{})
	go func() { w.requests.Wait(); close(idle) }()
	timer := time.NewTimer(drainTimeout)
	defer timer.Stop()
	select {
	case <-idle:
	case <-w.exited:
		return
	case <-timer.C:
	}
	w.kill()
}

type manager struct {
	github   *http.Client
	official officialIndex
	s        store
	ops      sync.Mutex        // serialize transitions without blocking requests during cold starts
	desired  map[string]string // persisted last-known activation, including failed restores
	mu       sync.RWMutex
	running  map[string]*worker
	children map[*worker]struct{} // includes retiring workers until their last request leaves
}

func newManager(s store) (*manager, error) {
	if err := os.MkdirAll(s.root(), 0700); err != nil {
		return nil, err
	}
	desired, err := s.readActive()
	if err != nil {
		return nil, err
	}
	if err := s.cleanInterruptedChanges(desired); err != nil {
		return nil, err
	}
	repos, err := readRepositories(s.dir)
	if err != nil {
		return nil, err
	}
	for _, r := range repos {
		s.trust, err = s.trust.WithAuthor(r.ID, r.PublicKey)
		if err != nil {
			return nil, err
		}
	}
	return &manager{s: s, github: githubClient(), desired: desired, running: map[string]*worker{}, children: map[*worker]struct{}{}}, nil
}

func (m *manager) restore(ctx context.Context) {
	m.ops.Lock()
	defer m.ops.Unlock()
	for id, version := range m.desired {
		m.mu.RLock()
		w := m.running[id]
		m.mu.RUnlock()
		if w != nil {
			select {
			case <-w.exited:
			default:
				continue
			}
		}
		if err := m.activate(ctx, id, version); err != nil {
			log.Printf("plugin %s@%s restore: %v", id, version, err)
		}
	}
}

func (m *manager) activate(ctx context.Context, id, version string) error {
	if err := bundleName(id, version); err != nil {
		return err
	}
	m.mu.RLock()
	old := m.running[id]
	m.mu.RUnlock()
	if old != nil && old.manifest.Version == version {
		select {
		case <-old.exited:
		default:
			return nil
		}
	}
	next, err := startWorker(ctx, m.s, id, version)
	if err != nil {
		return err
	}
	if m.desired[id] != version {
		versions := maps.Clone(m.desired)
		versions[id] = version
		if err = m.s.saveActive(versions); err != nil {
			next.kill()
			return err
		}
		m.desired = versions
	}
	m.mu.Lock()
	m.running[id] = next
	m.children[next] = struct{}{}
	m.mu.Unlock()
	go func() {
		<-next.exited
		m.mu.Lock()
		delete(m.children, next)
		m.mu.Unlock()
	}()
	if old != nil {
		go old.retire()
	}
	return nil
}

func (m *manager) remove(id, version string) error {
	if err := bundleName(id, version); err != nil {
		return err
	}
	path := m.s.path(id, version)
	if _, err := os.Stat(path); err != nil {
		return err
	}
	if m.desired[id] == version {
		versions := maps.Clone(m.desired)
		delete(versions, id)
		if err := m.s.saveActive(versions); err != nil {
			return err
		}
		m.desired = versions
		m.mu.Lock()
		old := m.running[id]
		delete(m.running, id)
		m.mu.Unlock()
		if old != nil {
			go old.retire()
		}
	}
	retiring := filepath.Join(filepath.Dir(path), ".remove-"+version)
	if err := os.Rename(path, retiring); err != nil {
		return err
	}
	return os.RemoveAll(retiring)
}

// uninstall runs under ops. The directory rename detaches every installed version
// together. A new installation can reuse the ID while old workers finish.
func (m *manager) uninstall(id string) error {
	if !validID.MatchString(id) {
		return errors.New("invalid plugin id")
	}
	dir := filepath.Join(m.s.root(), id)
	if _, err := os.Stat(dir); err != nil {
		return err
	}
	pending, err := os.MkdirTemp(m.s.root(), ".uninstall-"+id+".")
	if err != nil {
		return err
	}
	detached := filepath.Join(pending, id)
	if err = os.Rename(dir, detached); err != nil {
		os.Remove(pending)
		return err
	}
	if m.desired[id] != "" {
		versions := maps.Clone(m.desired)
		delete(versions, id)
		if err = m.s.saveActive(versions); err != nil {
			if rollbackErr := os.Rename(detached, dir); rollbackErr != nil {
				return errors.Join(err, rollbackErr)
			}
			os.Remove(pending)
			return err
		}
		m.desired = versions
	}
	m.mu.Lock()
	active := m.running[id]
	delete(m.running, id)
	var draining []<-chan struct{}
	for child := range m.children {
		if child.manifest.ID == id {
			draining = append(draining, child.exited)
		}
	}
	m.mu.Unlock()
	if active != nil {
		go active.retire()
	}
	go func() {
		for _, exited := range draining {
			<-exited
		}
		if err := os.RemoveAll(pending); err != nil {
			log.Printf("plugin %s uninstall cleanup: %v", id, err)
		}
	}()
	return nil
}

func (m *manager) acquire(id, format string) (*worker, int) {
	m.mu.RLock()
	defer m.mu.RUnlock()
	w := m.running[id]
	if w == nil {
		return nil, http.StatusServiceUnavailable
	}
	select {
	case <-w.exited:
		return nil, http.StatusServiceUnavailable
	default:
	}
	if !slices.Contains(w.manifest.Formats, format) {
		return nil, http.StatusBadRequest
	}
	w.requests.Add(1)
	return w, 0
}
