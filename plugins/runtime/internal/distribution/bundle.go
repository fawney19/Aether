// Package distribution defines the signed artifact shared by the registry and plugin hosts.
package distribution

import (
	"archive/zip"
	"bytes"
	"crypto/ed25519"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
)

const MaxIntroductionBytes = 16 << 10
const MaxBinary = 256 << 20
const MaxArchive = MaxBinary + (2 << 20)

var ValidID = regexp.MustCompile(`^[a-z][a-z0-9-]{0,63}$`)
var ValidVersion = regexp.MustCompile(`^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$`)
var platform = regexp.MustCompile(`^[a-z][a-z0-9]{0,23}$`)
var formats = []string{"openai:chat", "openai:responses", "claude:messages", "gemini:generate_content"}

// Integration identifies the Aether extension point and provider configuration used by a plugin.
type Integration struct {
	Kind         string `json:"kind,omitempty" toml:"kind"`
	ProviderType string `json:"provider_type,omitempty" toml:"provider_type"`
}

// Resolved fills in the defaults for releases predating the provider-type contract.
func (i Integration) Resolved(id string, native []string) Integration {
	if i.Kind == "" {
		i.Kind = "provider"
	}
	if i.ProviderType == "" {
		i.ProviderType = "custom"
		if id == "codex" && slices.Contains(native, "openai:responses") {
			i.ProviderType = "codex"
		}
	}
	return i
}

func (i Integration) Validate(id string, native []string) error {
	resolved := i.Resolved(id, native)
	if resolved.Kind != "provider" {
		return fmt.Errorf("unsupported plugin kind %q", resolved.Kind)
	}
	switch resolved.ProviderType {
	case "custom":
	case "codex":
		if !slices.Contains(native, "openai:responses") {
			return errors.New("codex provider type requires openai:responses")
		}
	default:
		return fmt.Errorf("unsupported provider_type %q", resolved.ProviderType)
	}
	return nil
}

// Auth and Features describe the v1 HTTP/SSE contract. They describe the
// worker itself. AE may still offer additional built-in operations.
type Auth struct {
	Profile string `json:"profile" toml:"profile"`
}
type Features struct {
	Stream         bool `json:"stream" toml:"stream"`
	WebSocket      bool `json:"websocket" toml:"websocket"`
	ModelDiscovery bool `json:"model_discovery" toml:"model_discovery"`
	QuotaQuery     bool `json:"quota_query" toml:"quota_query"`
}

func (m Manifest) AuthProfile() string {
	if m.Integration.Resolved(m.ID, m.Formats).ProviderType == "codex" {
		return "codex_oauth"
	}
	return "api_key"
}

func (m Manifest) ValidateContract() error {
	if err := m.Integration.Validate(m.ID, m.Formats); err != nil {
		return err
	}
	if m.Auth != nil && m.Auth.Profile != m.AuthProfile() {
		return errors.New("plugin auth.profile must match the declared provider type")
	}
	// v1 promises JSON and SSE for every native format. Do not publish
	// unimplemented operations as capabilities or silently route them.
	if f := m.Capabilities; f != nil && (!f.Stream || f.WebSocket || f.ModelDiscovery || f.QuotaQuery) {
		return errors.New("provider API v1 requires HTTP/SSE and supports no additional operations")
	}
	return nil
}

type Manifest struct {
	Auth         *Auth     `json:"auth,omitempty"`
	Capabilities *Features `json:"capabilities,omitempty"`
	Integration
	API          int      `json:"api_version"`
	ID           string   `json:"id"`
	Version      string   `json:"version"`
	Formats      []string `json:"formats"`
	SHA256       string   `json:"sha256"`
	OS           string   `json:"os,omitempty"`
	Arch         string   `json:"arch,omitempty"`
	Name         string   `json:"name,omitempty"`
	Description  string   `json:"description,omitempty"`
	Introduction string   `json:"introduction,omitempty"`
	Author       string   `json:"author,omitempty"`
}

type Catalog struct {
	Plugins []Manifest `json:"plugins"`
}

func ValidPlatform(osName, arch string) bool {
	return platform.MatchString(osName) && platform.MatchString(arch)
}
func ValidPackage(id, version string) bool {
	return ValidID.MatchString(id) && ValidVersion.MatchString(version)
}

func VerifyManifest(data, sig []byte, key ed25519.PublicKey, id, version string) (Manifest, error) {
	var m Manifest
	raw, err := base64.StdEncoding.DecodeString(strings.TrimSpace(string(sig)))
	if err != nil || len(key) != ed25519.PublicKeySize || !ed25519.Verify(key, data, raw) {
		return m, errors.New("invalid manifest signature")
	}
	if err = json.Unmarshal(data, &m); err != nil {
		return m, err
	}
	sum, err := hex.DecodeString(m.SHA256)
	if err != nil || len(sum) != sha256.Size || !ValidPackage(id, version) || m.ID != id || m.Version != version || m.API != 1 || len(m.Formats) == 0 {
		return m, errors.New("invalid plugin manifest")
	}
	if err := ValidateFormats(m.Formats); err != nil {
		return m, err
	}
	if err := m.ValidateContract(); err != nil {
		return m, err
	}
	if (m.OS != "" || m.Arch != "") && !ValidPlatform(m.OS, m.Arch) {
		return m, errors.New("invalid plugin platform")
	}
	if err := ValidateDisplay(m.Name, m.Author, m.Description, m.Introduction); err != nil {
		return m, err
	}
	return m, nil
}

func ValidateDisplay(name, author, description, introduction string) error {
	if len(name) > 256 || len(author) > 256 || len(description) > 4096 || len(introduction) > MaxIntroductionBytes {
		return errors.New("plugin metadata too long")
	}
	return nil
}

func ValidateFormats(values []string) error {
	if len(values) == 0 {
		return errors.New("missing plugin formats")
	}
	for i, format := range values {
		if !slices.Contains(formats, format) || slices.Contains(values[:i], format) {
			return fmt.Errorf("invalid or duplicate format %q", format)
		}
	}
	return nil
}

// Extract accepts only the three root-level regular files in a provider bundle.
// A nonempty dest must be a private, empty scratch directory owned by the caller.
func Extract(archive *os.File, dest, id, version, osName, arch string, key ed25519.PublicKey) (Manifest, error) {
	var m Manifest
	info, err := archive.Stat()
	if err != nil {
		return m, err
	}
	if info.Size() > MaxArchive {
		return m, errors.New("plugin archive exceeds limit")
	}
	z, err := zip.NewReader(archive, info.Size())
	if err != nil {
		return m, err
	}
	if len(z.File) != 3 {
		return m, errors.New("expected manifest.json, manifest.sig and plugin")
	}
	files := map[string]*zip.File{}
	limits := map[string]int64{"manifest.json": 64 << 10, "manifest.sig": 1024, "plugin": MaxBinary}
	for _, f := range z.File {
		max, ok := limits[f.Name]
		if !ok || files[f.Name] != nil || !f.Mode().IsRegular() || f.UncompressedSize64 > uint64(max) {
			return m, errors.New("invalid plugin archive entry")
		}
		files[f.Name] = f
	}
	var data, sig bytes.Buffer
	for name, buffer := range map[string]*bytes.Buffer{"manifest.json": &data, "manifest.sig": &sig} {
		if err = copyEntry(files[name], buffer, limits[name]); err != nil {
			return m, err
		}
	}
	m, err = VerifyManifest(data.Bytes(), sig.Bytes(), key, id, version)
	if err != nil {
		return m, err
	}
	if !ValidPlatform(osName, arch) || m.OS != osName || m.Arch != arch {
		return m, errors.New("signed plugin platform mismatch")
	}
	hash := sha256.New()
	var target io.Writer = hash
	var out *os.File
	if dest != "" {
		out, err = os.OpenFile(filepath.Join(dest, "plugin"), os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0500)
		if err != nil {
			return m, err
		}
		target = io.MultiWriter(hash, out)
	}
	err = copyEntry(files["plugin"], target, MaxBinary)
	if out != nil {
		closeErr := out.Close()
		if err == nil {
			err = closeErr
		}
	}
	if err != nil {
		return m, err
	}
	if files["plugin"].UncompressedSize64 == 0 || !strings.EqualFold(m.SHA256, hex.EncodeToString(hash.Sum(nil))) {
		return m, errors.New("plugin executable SHA-256 verification failed")
	}
	if dest != "" {
		if err = os.WriteFile(filepath.Join(dest, "manifest.json"), data.Bytes(), 0400); err != nil {
			return m, err
		}
		if err = os.WriteFile(filepath.Join(dest, "manifest.sig"), sig.Bytes(), 0400); err != nil {
			return m, err
		}
	}
	return m, nil
}

func copyEntry(f *zip.File, w io.Writer, max int64) error {
	reader, err := f.Open()
	if err != nil {
		return err
	}
	defer reader.Close()
	n, err := io.Copy(w, io.LimitReader(reader, max+1))
	if err != nil {
		return err
	}
	if n > max || n != int64(f.UncompressedSize64) {
		return errors.New("invalid entry size")
	}
	return nil
}
