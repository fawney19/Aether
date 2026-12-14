package main

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"time"

	"aether.local/provider-plugins/internal/distribution"
)

func registryRequest(ctx context.Context, path string) (*http.Response, error) {
	value := strings.TrimSpace(os.Getenv("AETHER_PLUGIN_REGISTRY_URL"))
	if value == "" {
		return nil, errors.New("plugin registry is not configured")
	}
	u, err := url.Parse(value)
	if err != nil || !u.IsAbs() || u.Host == "" || (u.Scheme != "http" && u.Scheme != "https") || u.User != nil || u.RawQuery != "" || u.Fragment != "" {
		return nil, errors.New("invalid plugin registry URL")
	}
	request, err := http.NewRequestWithContext(ctx, http.MethodGet, strings.TrimRight(value, "/")+path, nil)
	if err != nil {
		return nil, err
	}
	client := &http.Client{Timeout: 3 * time.Minute, CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }}
	res, err := client.Do(request)
	if err != nil {
		return nil, err
	}
	if res.StatusCode != http.StatusOK {
		res.Body.Close()
		if res.StatusCode == http.StatusNotFound {
			return nil, os.ErrNotExist
		}
		return nil, fmt.Errorf("plugin registry returned HTTP %d", res.StatusCode)
	}
	return res, nil
}

func loadCatalog(ctx context.Context) (distribution.Catalog, error) {
	result := distribution.Catalog{Plugins: []distribution.Manifest{}}
	res, err := registryRequest(ctx, "/v1/catalog?os="+runtime.GOOS+"&arch="+runtime.GOARCH)
	if err != nil {
		return result, err
	}
	defer res.Body.Close()
	const maxSize = 8 << 20
	raw, err := io.ReadAll(io.LimitReader(res.Body, maxSize+1))
	if err != nil {
		return result, err
	}
	if len(raw) > maxSize {
		return result, errors.New("registry catalog too large")
	}
	if err = json.Unmarshal(raw, &result); err != nil || result.Plugins == nil {
		return result, errors.New("invalid registry catalog")
	}
	for _, m := range result.Plugins {
		if err := m.ValidateContract(); err != nil {
			return result, err
		}
		if !distribution.ValidPackage(m.ID, m.Version) || m.OS != runtime.GOOS || m.Arch != runtime.GOARCH {
			return result, errors.New("invalid catalog release")
		}
	}
	return result, nil
}

func (host *manager) installRegistry(ctx context.Context, id, ver string) error {
	if err := bundleName(id, ver); err != nil {
		return err
	}
	res, err := registryRequest(ctx, "/v1/packages/"+id+"/"+ver+"/"+runtime.GOOS+"/"+runtime.GOARCH)
	if err != nil {
		return err
	}
	defer res.Body.Close()
	return host.installArchiveFrom(ctx, id, ver, res, nil, false, nil)
}

func (host *manager) installArchiveFrom(ctx context.Context, id, ver string, res *http.Response, repo *repository, official bool, expected []byte) error {
	// Registration replaces the trust snapshot. Pin this download to its
	// starting identity and recheck it again at commit.
	host.ops.Lock()
	s := host.s
	host.ops.Unlock()
	var reviewed *repository
	if official {
		reviewed = repo
		var err error
		s.trust, err = s.trust.WithAuthor(id, repo.PublicKey)
		if err != nil {
			return err
		}
	}
	if res.ContentLength > distribution.MaxArchive {
		return errors.New("archive exceeds size limit")
	}
	// Stage outside the live plugin directory so uninstall and list can proceed.
	temp, err := os.MkdirTemp(s.root(), ".download-")
	if err != nil {
		return err
	}
	defer os.RemoveAll(temp)
	file, err := os.CreateTemp(temp, "archive-")
	if err != nil {
		return err
	}
	defer file.Close()
	size, err := io.Copy(file, io.LimitReader(res.Body, distribution.MaxArchive+1))
	if err != nil {
		return err
	}
	if size > distribution.MaxArchive {
		return errors.New("archive exceeds size limit")
	}
	m, err := distribution.Extract(file, temp, id, ver, runtime.GOOS, runtime.GOARCH, s.trust.Key(id))
	if err != nil {
		return err
	}
	if err = file.Close(); err != nil {
		return err
	}
	if err = os.Remove(file.Name()); err != nil {
		return err
	}
	if repo != nil && !repo.accepts(m) {
		return errors.New("signed release provider type does not match the repository descriptor")
	}
	if expected != nil {
		raw, err := os.ReadFile(filepath.Join(temp, "manifest.json"))
		if err != nil || !bytes.Equal(expected, raw) {
			return errors.New("package differs from the signed version metadata")
		}
	}
	host.ops.Lock()
	defer host.ops.Unlock()
	if err := ctx.Err(); err != nil {
		return err
	}
	current := host.s.trust
	if official {
		current, err = current.WithAuthor(id, repo.PublicKey)
		if err != nil {
			return err
		}
	}
	if !bytes.Equal(current.Key(id), s.trust.Key(id)) {
		return errors.New("publisher changed during download")
	}
	if repo != nil && !official {
		repos, err := readRepositories(s.dir)
		if err != nil {
			return err
		}
		found := false
		for _, item := range repos {
			if item.ID == repo.ID && item.URL == repo.URL && item.PublicKey == repo.PublicKey && item.accepts(m) {
				found = true
				break
			}
		}
		if !found {
			return errors.New("plugin repository changed during download")
		}
	}
	if err := s.checkPublishers(id, reviewed); err != nil {
		return err
	}
	if err := os.MkdirAll(filepath.Dir(s.path(id, ver)), 0700); err != nil {
		return err
	}
	dest := s.path(id, ver)
	if _, err = os.Stat(dest); err == nil {
		// The staged installer applies the same immutable-release check on retry.
		if err = s.installFrom(temp, id, ver); err != nil {
			return err
		}
		if official {
			return writeStateJSON(dest, receiptFile, officialReceipt{Repository: repo.URL, PublicKey: repo.PublicKey})
		}
		return nil
	} else if !os.IsNotExist(err) {
		return err
	}
	if official {
		if err = writeStateJSON(temp, receiptFile, officialReceipt{Repository: repo.URL, PublicKey: repo.PublicKey}); err != nil {
			return err
		}
	}
	return os.Rename(temp, dest)
}
