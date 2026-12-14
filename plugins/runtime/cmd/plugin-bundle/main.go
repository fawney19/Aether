// Command plugin-bundle creates, builds, signs and publishes provider plugins.
package main

import (
	"crypto/ed25519"
	"crypto/rand"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"regexp"
	"strings"

	"aether.local/provider-plugins/internal/distribution"
)

var safeID = regexp.MustCompile(`^[a-z][a-z0-9-]{0,63}$`)
var safeVersion = regexp.MustCompile(`^[a-zA-Z0-9][a-zA-Z0-9._-]{0,63}$`)

func keygen(path string) error {
	pub, private, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		return err
	}
	file, err := os.OpenFile(path, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0600)
	if err != nil {
		return err
	}
	_, err = fmt.Fprintln(file, base64.StdEncoding.EncodeToString(private.Seed()))
	closeErr := file.Close()
	if err := errors.Join(err, closeErr); err != nil {
		return err
	}
	fmt.Println(base64.StdEncoding.EncodeToString(pub))
	return nil
}

func pack(args []string) error {
	flags := flag.NewFlagSet("pack", flag.ContinueOnError)
	id := flags.String("id", "", "plugin ID")
	version := flags.String("version", "", "release version")
	formats := flags.String("formats", "", "comma-separated native formats")
	providerType := flags.String("provider-type", "", "provider configuration: custom or codex")
	key := flags.String("key", "", "private signing seed file")
	bin := flags.String("bin", "", "executable built for the host")
	dir := flags.String("staging", "", "output staging directory")
	if err := flags.Parse(args); err != nil {
		return err
	}
	if flags.NArg() != 0 || !safeID.MatchString(*id) || !safeVersion.MatchString(*version) || *dir == "" || *bin == "" || *key == "" {
		return errors.New("pack requires -id, -version, -formats, -bin, -key and -staging")
	}
	native := strings.Split(*formats, ",")
	if err := validateFormats(native); err != nil {
		return err
	}
	return writeBundle(*dir, *bin, *key, manifest{Integration: distribution.Integration{ProviderType: *providerType}, API: 1, ID: *id, Version: *version, Formats: native})
}

func validateFormats(native []string) error {
	if len(native) == 0 {
		return errors.New("at least one native format is required")
	}
	seen := make(map[string]bool)
	for _, format := range native {
		switch format {
		case "openai:chat", "openai:responses", "claude:messages", "gemini:generate_content":
		default:
			return fmt.Errorf("unknown native format %q", format)
		}
		if seen[format] {
			return fmt.Errorf("duplicate native format %q", format)
		}
		seen[format] = true
	}
	return nil
}

func writeBundle(dir, bin, key string, meta manifest) error {
	if err := meta.ValidateContract(); err != nil {
		return err
	}
	if meta.ProviderType != "" {
		meta.Integration = meta.Integration.Resolved(meta.ID, meta.Formats)
	}
	secret, err := os.ReadFile(key)
	if err != nil {
		return err
	}
	seed, err := base64.StdEncoding.DecodeString(strings.TrimSpace(string(secret)))
	if err != nil || len(seed) != ed25519.SeedSize {
		return errors.New("invalid signing seed")
	}
	binary, err := os.Open(bin)
	if err != nil {
		return err
	}
	defer binary.Close()
	parent := filepath.Join(dir, meta.ID)
	if err := os.MkdirAll(parent, 0755); err != nil {
		return err
	}
	tmp, err := os.MkdirTemp(parent, ".bundle-")
	if err != nil {
		return err
	}
	defer os.RemoveAll(tmp)
	out, err := os.OpenFile(filepath.Join(tmp, "plugin"), os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0755)
	if err != nil {
		return err
	}
	hash := sha256.New()
	_, err = io.Copy(io.MultiWriter(out, hash), binary)
	if err := errors.Join(err, out.Close()); err != nil {
		return err
	}
	meta.SHA256 = hex.EncodeToString(hash.Sum(nil))
	manifest, err := json.Marshal(meta)
	if err != nil {
		return err
	}
	sig := ed25519.Sign(ed25519.NewKeyFromSeed(seed), manifest)
	for name, data := range map[string][]byte{
		"manifest.json": manifest,
		"manifest.sig":  []byte(base64.StdEncoding.EncodeToString(sig)),
	} {
		if err := os.WriteFile(filepath.Join(tmp, name), data, 0644); err != nil {
			return err
		}
	}
	if err := os.Chmod(tmp, 0755); err != nil {
		return err
	}
	return os.Rename(tmp, filepath.Join(parent, meta.Version))
}

func main() {
	var err error
	switch {
	case len(os.Args) > 1 && os.Args[1] == "init":
		err = initProject(os.Args[2:])
	case len(os.Args) > 1 && os.Args[1] == "build":
		err = build(os.Args[2:])
	case len(os.Args) > 1 && os.Args[1] == "publish":
		err = publish(os.Args[2:])
	case len(os.Args) == 3 && os.Args[1] == "keygen":
		err = keygen(os.Args[2])
	case len(os.Args) >= 2 && os.Args[1] == "pack":
		err = pack(os.Args[2:])
	default:
		err = errors.New("usage: plugin-bundle init|build|publish|pack -help  |  keygen <new-key-file>")
	}
	if err != nil && !errors.Is(err, flag.ErrHelp) {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}
