package main

import (
	"bytes"
	"context"
	"crypto/ed25519"
	"crypto/sha1"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"time"

	"github.com/BurntSushi/toml"
)

// The reviewed branch and publisher list are fixed. A catalog or a release
// returned by a user-configured server cannot nominate an official source.
const catalogBase = "https://api.github.com/repos/fawney19/Aether"
const catalogPath = "/contents/plugins/catalog?ref=main"
const descriptorLimit = 64 << 10

var errOfficialDirectoryNotFound = fmt.Errorf("official plugin directory: %w", os.ErrNotExist)

type officialIndex struct {
	mu    sync.Mutex
	next  time.Time
	repos []repository
	blobs map[string]repository
	err   error
}

func githubFile(ctx context.Context, client *http.Client, address string) ([]byte, error) {
	res, err := githubGET(ctx, client, address, "application/vnd.github.raw+json")
	if err != nil {
		return nil, err
	}
	defer res.Body.Close()
	raw, err := io.ReadAll(io.LimitReader(res.Body, descriptorLimit+1))
	if len(raw) > descriptorLimit {
		return nil, errors.New("plugin descriptor exceeds 64 KiB")
	}
	return raw, err
}

func decodeDescriptor(raw []byte) (repository, error) {
	var r repository
	meta, err := toml.Decode(string(raw), &r)
	if err != nil {
		return r, err
	}
	for _, key := range meta.Keys() {
		switch key.String() {
		case "id", "kind", "provider_type", "repository", "public_key", "name", "description", "introduction", "formats", "author", "auth", "auth.profile", "capabilities", "capabilities.stream", "capabilities.websocket", "capabilities.model_discovery", "capabilities.quota_query":
		default:
			return r, fmt.Errorf("unknown plugin descriptor key %s", key)
		}
	}
	url, err := canonicalRepo(r.URL)
	if err != nil || !strings.EqualFold(url, r.URL) {
		return r, errors.New("expected a canonical GitHub repository URL")
	}
	r.URL = url
	if err = r.validate(); err != nil {
		return r, err
	}
	key, err := base64.StdEncoding.DecodeString(r.PublicKey)
	if err != nil || len(key) != ed25519.PublicKeySize || base64.StdEncoding.EncodeToString(key) != r.PublicKey {
		return r, errors.New("invalid Ed25519 public_key")
	}
	return r, nil
}

// Snapshots are shared by discovery and installation, while Git blob contents
// are reused across snapshots. A failed refresh never grants stale approval.
func (m *manager) officialRepositories(ctx context.Context) ([]repository, error) {
	c := &m.official
	c.mu.Lock()
	defer c.mu.Unlock()
	if time.Now().Before(c.next) {
		return c.repos, c.err
	}
	ctx, cancel := context.WithTimeout(ctx, 12*time.Second)
	defer cancel()
	repos, blobs, err := loadOfficialIndex(ctx, m.github, c.blobs)
	if ctx.Err() != nil && errors.Is(ctx.Err(), context.Canceled) {
		return nil, ctx.Err()
	}
	c.repos, c.err = repos, err
	if err != nil {
		c.next = time.Now().Add(15 * time.Second)
	} else {
		c.blobs = blobs
		c.next = time.Now().Add(time.Minute)
	}
	return c.repos, c.err
}

func loadOfficialIndex(ctx context.Context, client *http.Client, cached map[string]repository) ([]repository, map[string]repository, error) {
	var entries []struct{ Name, Type, Sha string }
	_, err := readGithubJSON(ctx, client, catalogBase+catalogPath, "application/vnd.github+json", 2<<20, &entries)
	if errors.Is(err, os.ErrNotExist) {
		return nil, nil, errOfficialDirectoryNotFound
	}
	if err != nil {
		return nil, nil, fmt.Errorf("official plugin directory: %w", err)
	}
	if entries == nil || len(entries) >= 1000 {
		return nil, nil, errors.New("incomplete official plugin directory")
	}
	blobs := map[string]repository{}
	repos := make([]repository, 0, len(entries))
	seen := map[string]bool{}
	for _, entry := range entries {
		if !strings.HasSuffix(entry.Name, ".toml") {
			continue
		}
		id := strings.TrimSuffix(entry.Name, ".toml")
		hash, err := hex.DecodeString(entry.Sha)
		if err != nil || len(hash) != sha1.Size || !validID.MatchString(id) || entry.Type != "file" {
			return nil, nil, fmt.Errorf("invalid official catalog entry %s", entry.Name)
		}
		r, ok := cached[entry.Sha]
		if !ok {
			raw, err := githubFile(ctx, client, catalogBase+"/git/blobs/"+entry.Sha)
			if err != nil {
				return nil, nil, err
			}
			sum := sha1.New()
			fmt.Fprintf(sum, "blob %d%c", len(raw), 0)
			sum.Write(raw)
			if !bytes.Equal(sum.Sum(nil), hash) {
				return nil, nil, fmt.Errorf("Git blob mismatch for %s", entry.Name)
			}
			r, err = decodeDescriptor(raw)
			if err != nil {
				return nil, nil, fmt.Errorf("%s: %w", entry.Name, err)
			}
		}
		if r.ID != id || seen[r.URL] {
			return nil, nil, fmt.Errorf("conflicting official descriptor %s", entry.Name)
		}
		seen[r.URL] = true
		blobs[entry.Sha] = r
		repos = append(repos, r)
	}
	return repos, blobs, nil
}

// This receipt is written only after verifying an archive against an approved
// descriptor. The staged installer never copies it from the input directory.
type officialReceipt struct {
	Repository string `json:"repository"`
	PublicKey  string `json:"public_key"`
}

const receiptFile = "official-receipt.json"

func readReceipt(dir string) (*officialReceipt, error) {
	raw, err := smallFile(filepath.Join(dir, receiptFile), 4096)
	if errors.Is(err, os.ErrNotExist) {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	var r officialReceipt
	if err = json.Unmarshal(raw, &r); err != nil {
		return nil, err
	}
	if url, err := canonicalRepo(r.Repository); err != nil || url != r.Repository {
		return nil, errors.New("invalid installed plugin origin")
	}
	return &r, nil
}

func (s store) installedManifest(id, version string) (manifest, *officialReceipt, error) {
	dir := s.path(id, version)
	receipt, err := readReceipt(dir)
	if err != nil {
		return manifest{}, nil, err
	}
	if receipt != nil {
		s.trust, err = s.trust.WithAuthor(id, receipt.PublicKey)
		if err != nil {
			return manifest{}, nil, err
		}
	}
	m, _, _, err := s.verifyManifest(dir, id, version)
	return m, receipt, err
}

// Versions sharing an ID (including already active versions) must belong to
// the same signing identity. Check before changing any installed file.
func (s store) checkPublishers(id string, repo *repository) error {
	versions, err := os.ReadDir(filepath.Join(s.root(), id))
	if errors.Is(err, os.ErrNotExist) {
		return nil
	}
	if err != nil {
		return err
	}
	for _, v := range versions {
		if !v.IsDir() || !validVersion.MatchString(v.Name()) {
			continue
		}
		dir := s.path(id, v.Name())
		receipt, err := readReceipt(dir)
		if err != nil {
			return err
		}
		if repo == nil && receipt == nil {
			continue
		}
		if repo != nil && receipt != nil && repo.URL != receipt.Repository {
			return errors.New("plugin ID belongs to another official repository")
		}
		if _, _, _, err = s.verifyManifest(dir, id, v.Name()); err != nil {
			return fmt.Errorf("installed plugin has a different or unverifiable signer: %w", err)
		}
	}
	return nil
}
