package main

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"io"
	"os"
	"path/filepath"
	"strings"

	"aether.local/provider-plugins/internal/distribution"
	"runtime"
)

var validID = distribution.ValidID
var validVersion = distribution.ValidVersion

type manifest = distribution.Manifest

type store struct {
	dir, staging string
	trust        distribution.Trust
}

func bundleName(id, version string) error {
	if !validID.MatchString(id) || !validVersion.MatchString(version) {
		return errors.New("invalid plugin id or version")
	}
	return nil
}

func smallFile(path string, limit int64) ([]byte, error) {
	file, err := regularFile(path)
	if err != nil {
		return nil, err
	}
	defer file.Close()
	data, err := io.ReadAll(io.LimitReader(file, limit+1))
	if int64(len(data)) > limit {
		return nil, errors.New("metadata exceeds size limit")
	}
	return data, err
}

func regularFile(path string) (*os.File, error) {
	info, err := os.Lstat(path)
	if err != nil {
		return nil, err
	}
	if !info.Mode().IsRegular() {
		return nil, errors.New("bundle entries must be regular files")
	}
	return os.Open(path)
}

func (s store) root() string                   { return filepath.Join(s.dir, "bundles") }
func (s store) path(id, version string) string { return filepath.Join(s.root(), id, version) }

func (s store) cleanInterruptedChanges(desired map[string]string) error {
	ids, err := os.ReadDir(s.root())
	if err != nil {
		return err
	}
	for _, id := range ids {
		if id.IsDir() && strings.HasPrefix(id.Name(), ".download-") {
			if err := os.RemoveAll(filepath.Join(s.root(), id.Name())); err != nil {
				return err
			}
			continue
		}
		if id.IsDir() && strings.HasPrefix(id.Name(), ".uninstall-") {
			plugin, _, ok := strings.Cut(strings.TrimPrefix(id.Name(), ".uninstall-"), ".")
			if !ok || !validID.MatchString(plugin) {
				continue
			}
			// A crash can occur after the bundle was detached but before its
			// activation was cleared. Preserve any subsequent reinstallation.
			if desired[plugin] != "" {
				_, err := os.Stat(filepath.Join(s.root(), plugin))
				if errors.Is(err, os.ErrNotExist) {
					delete(desired, plugin)
					if err := s.saveActive(desired); err != nil {
						return err
					}
				} else if err != nil {
					return err
				}
			}
			if err := os.RemoveAll(filepath.Join(s.root(), id.Name())); err != nil {
				return err
			}
			continue
		}
		if !id.IsDir() || !validID.MatchString(id.Name()) {
			continue
		}
		dir := filepath.Join(s.root(), id.Name())
		entries, err := os.ReadDir(dir)
		if err != nil {
			return err
		}
		for _, entry := range entries {
			if strings.HasPrefix(entry.Name(), ".install-") || strings.HasPrefix(entry.Name(), ".remove-") {
				if err = os.RemoveAll(filepath.Join(dir, entry.Name())); err != nil {
					return err
				}
			}
		}
	}
	return nil
}

func (s store) verifyManifest(dir, id, version string) (manifest, []byte, []byte, error) {
	var m manifest
	data, err := smallFile(filepath.Join(dir, "manifest.json"), 64*1024)
	if err != nil {
		return m, nil, nil, err
	}
	sig, err := smallFile(filepath.Join(dir, "manifest.sig"), 1024)
	if err != nil {
		return m, nil, nil, err
	}
	m, err = distribution.VerifyManifest(data, sig, s.trust.Key(id), id, version)
	if err != nil {
		return m, nil, nil, err
	}
	if m.OS != "" && (m.OS != runtime.GOOS || m.Arch != runtime.GOARCH) {
		return m, nil, nil, errors.New("plugin incompatible with host platform")
	}
	return m, data, sig, nil
}

func verifiedCopy(destination io.Writer, path, expected string) error {
	in, err := regularFile(path)
	if err != nil {
		return err
	}
	defer in.Close()
	hash := sha256.New()
	const maxBinary = distribution.MaxBinary
	size, err := io.Copy(io.MultiWriter(destination, hash), io.LimitReader(in, maxBinary+1))
	if err != nil {
		return err
	}
	sum, err := hex.DecodeString(expected)
	if size == 0 || size > maxBinary || err != nil || !bytes.Equal(sum, hash.Sum(nil)) {
		return errors.New("plugin executable size or SHA-256 verification failed")
	}
	return nil
}

func (s store) install(id, version string) error {
	if err := bundleName(id, version); err != nil {
		return err
	}
	source := filepath.Join(s.staging, id, version)
	for _, dir := range []string{filepath.Dir(source), source} {
		info, err := os.Lstat(dir)
		if err != nil {
			return err
		}
		if !info.IsDir() {
			return errors.New("invalid staging directory")
		}
	}
	if err := s.checkPublishers(id, nil); err != nil {
		return err
	}
	return s.installFrom(source, id, version)
}

func (s store) installFrom(source, id, version string) error {
	m, data, sig, err := s.verifyManifest(source, id, version)
	if err != nil {
		return err
	}
	dest := s.path(id, version)
	if _, err = os.Stat(dest); err == nil {
		prior, err := smallFile(filepath.Join(dest, "manifest.json"), 64*1024)
		if err == nil && bytes.Equal(prior, data) {
			return verifiedCopy(io.Discard, filepath.Join(dest, "plugin"), m.SHA256)
		}
		return errors.New("version already exists with a different manifest")
	} else if !os.IsNotExist(err) {
		return err
	}
	if err = os.MkdirAll(filepath.Dir(dest), 0700); err != nil {
		return err
	}
	tmp, err := os.MkdirTemp(filepath.Dir(dest), ".install-")
	if err != nil {
		return err
	}
	defer os.RemoveAll(tmp)
	out, err := os.OpenFile(filepath.Join(tmp, "plugin"), os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0500)
	if err != nil {
		return err
	}
	err = verifiedCopy(out, filepath.Join(source, "plugin"), m.SHA256)
	closeErr := out.Close()
	if err != nil {
		return err
	}
	if closeErr != nil {
		return closeErr
	}
	if err = os.WriteFile(filepath.Join(tmp, "manifest.json"), data, 0400); err != nil {
		return err
	}
	if err = os.WriteFile(filepath.Join(tmp, "manifest.sig"), sig, 0400); err != nil {
		return err
	}
	return os.Rename(tmp, dest)
}

type versionInfo struct {
	MetadataVerified bool                  `json:"metadata_verified"`
	Auth             distribution.Auth     `json:"auth"`
	Capabilities     distribution.Features `json:"capabilities"`
	distribution.Integration
	ProviderTypeInferred bool     `json:"provider_type_inferred,omitempty"`
	Name                 string   `json:"name,omitempty"`
	Description          string   `json:"description,omitempty"`
	Introduction         string   `json:"introduction,omitempty"`
	Author               string   `json:"author,omitempty"`
	Source               string   `json:"source,omitempty"`
	Repository           string   `json:"repository,omitempty"`
	Version              string   `json:"version"`
	Formats              []string `json:"formats"`
}
type pluginInfo struct {
	ID            string        `json:"id"`
	ActiveVersion string        `json:"active_version"`
	Versions      []versionInfo `json:"versions"`
}

func installedVersion(m manifest, receipt *officialReceipt) versionInfo {
	v := versionInfo{
		MetadataVerified: true, Auth: distribution.Auth{Profile: m.AuthProfile()}, Capabilities: distribution.Features{Stream: true},
		Integration: m.Integration.Resolved(m.ID, m.Formats), ProviderTypeInferred: m.ProviderType == "",
		Version: m.Version, Formats: m.Formats,
		Name: m.Name, Description: m.Description, Introduction: m.Introduction, Author: m.Author,
	}
	if receipt != nil {
		v.Source = "official"
		v.Repository = receipt.Repository
	}
	return v
}

func (s store) list(active map[string]string) ([]pluginInfo, error) {
	page, err := s.page(active, 0, int(^uint(0)>>1), false)
	return page.Plugins, err
}

// os.ReadDir gives stable ordering. Only verify/read the selected manifests,
// including when one plugin has hundreds of historical builds.
func (s store) page(active map[string]string, offset, end int, summary bool) (installedPage, error) {
	page := installedPage{Plugins: []pluginInfo{}}
	ids, err := os.ReadDir(s.root())
	if err != nil {
		return page, err
	}
	for _, id := range ids {
		if !id.IsDir() || !validID.MatchString(id.Name()) {
			continue
		}
		p := pluginInfo{ID: id.Name(), ActiveVersion: active[id.Name()]}
		versions, err := os.ReadDir(filepath.Join(s.root(), p.ID))
		if err != nil {
			return page, err
		}
		for _, ver := range versions {
			if !ver.IsDir() || !validVersion.MatchString(ver.Name()) {
				continue
			}
			pos := page.Total
			page.Total++
			if pos < offset || pos >= end {
				continue
			}
			m, receipt, err := s.installedManifest(p.ID, ver.Name())
			if err != nil {
				return page, err
			}
			v := installedVersion(m, receipt)
			if summary {
				v.Introduction = ""
			}
			p.Versions = append(p.Versions, v)
		}
		if len(p.Versions) > 0 {
			page.Plugins = append(page.Plugins, p)
		}
	}
	return page, nil
}

func (s store) readActive() (map[string]string, error) {
	versions := map[string]string{}
	d, err := os.ReadFile(filepath.Join(s.dir, "active.json"))
	if os.IsNotExist(err) {
		return versions, nil
	}
	if err != nil {
		return nil, err
	}
	if err = json.Unmarshal(d, &versions); err != nil || versions == nil {
		return nil, errors.New("invalid active.json")
	}
	for id, v := range versions {
		if err = bundleName(id, v); err != nil {
			return nil, err
		}
	}
	return versions, nil
}

func (s store) saveActive(versions map[string]string) error {
	return writeStateJSON(s.dir, "active.json", versions)
}

func writeStateJSON(dir, name string, value any) error {
	data, err := json.Marshal(value)
	if err != nil {
		return err
	}
	f, err := os.CreateTemp(dir, ".state-")
	if err != nil {
		return err
	}
	defer os.Remove(f.Name())
	if _, err = f.Write(data); err == nil {
		err = f.Sync()
	}
	closeErr := f.Close()
	if err != nil {
		return err
	}
	if closeErr != nil {
		return closeErr
	}
	return os.Rename(f.Name(), filepath.Join(dir, name))
}
