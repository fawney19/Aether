package main

import (
	"archive/zip"
	_ "embed"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"

	"aether.local/provider-plugins/internal/distribution"
)

type manifest = distribution.Manifest

//go:embed main.go.tmpl
var starter []byte

func initProject(args []string) error {
	flags := flag.NewFlagSet("init", flag.ContinueOnError)
	dir := flags.String("dir", "", "new project directory (defaults to ID)")
	id := flags.String("id", "", "plugin ID")
	name := flags.String("name", "", "display name (defaults to ID)")
	desc := flags.String("description", "", "description shown in the plugin center")
	intro := flags.String("introduction", "", "multiline plain text shown in plugin details")
	author := flags.String("author", "", "author shown in the plugin center")
	formats := flags.String("formats", "openai:chat", "comma-separated native formats")
	providerType := flags.String("provider-type", "", "provider configuration: custom or codex")
	if err := flags.Parse(args); err != nil {
		return err
	}
	if flags.NArg() != 0 || !safeID.MatchString(*id) {
		return errors.New("init requires a valid -id")
	}
	if *dir == "" {
		*dir = *id
	}
	if *name == "" {
		*name = *id
	}
	meta := manifest{API: 1, ID: *id, Version: "1.0.0", Name: *name, Description: *desc, Introduction: *intro, Author: *author, Formats: strings.Split(*formats, ",")}
	meta.ProviderType = *providerType
	if err := meta.Integration.Validate(meta.ID, meta.Formats); err != nil {
		return err
	}
	meta.Integration = meta.Integration.Resolved(meta.ID, meta.Formats)
	meta.Auth = &distribution.Auth{Profile: meta.AuthProfile()}
	meta.Capabilities = &distribution.Features{Stream: true}
	if err := distribution.ValidateDisplay(meta.Name, meta.Author, meta.Description, meta.Introduction); err != nil {
		return err
	}
	if err := validateFormats(meta.Formats); err != nil {
		return err
	}
	if err := os.Mkdir(*dir, 0755); err != nil {
		return err
	}
	data, err := json.MarshalIndent(meta, "", "  ")
	if err != nil {
		return err
	}
	files := map[string][]byte{
		"plugin.json": append(data, '\n'),
		"go.mod":      []byte(fmt.Sprintf("module %s\n\ngo 1.22\n", *id)),
		"main.go":     starter,
	}
	for filename, content := range files {
		if err = os.WriteFile(filepath.Join(*dir, filename), content, 0644); err != nil {
			return err
		}
	}
	return nil
}

func build(args []string) error {
	flags := flag.NewFlagSet("build", flag.ContinueOnError)
	dir := flags.String("dir", ".", "project with plugin.json")
	target := flags.String("os", "linux", "target host OS")
	arch := flags.String("arch", runtime.GOARCH, "target host architecture")
	key := flags.String("key", "", "path to private signing seed")
	out := flags.String("out", "", "output ZIP path")
	bin := flags.String("bin", "", "existing executable for this target; skips go build")
	if err := flags.Parse(args); err != nil {
		return err
	}
	if flags.NArg() != 0 || *key == "" || *out == "" || !supportedTarget(*target, *arch) {
		return errors.New("build requires -key, -out and a supported target (linux/darwin, amd64/arm64)")
	}
	data, err := os.ReadFile(filepath.Join(*dir, "plugin.json"))
	if err != nil {
		return err
	}
	var meta manifest
	if err = json.Unmarshal(data, &meta); err != nil {
		return err
	}
	if meta.API != 1 || !safeID.MatchString(meta.ID) || !safeVersion.MatchString(meta.Version) {
		return errors.New("invalid api_version, id or version in plugin.json")
	}
	if err = distribution.ValidateDisplay(meta.Name, meta.Author, meta.Description, meta.Introduction); err != nil {
		return err
	}
	if err = validateFormats(meta.Formats); err != nil {
		return err
	}
	meta.OS, meta.Arch = *target, *arch
	if err = meta.Integration.Validate(meta.ID, meta.Formats); err != nil {
		return err
	}
	tmp, err := os.MkdirTemp("", "aether-plugin-build-")
	if err != nil {
		return err
	}
	defer os.RemoveAll(tmp)
	if *bin == "" {
		*bin = filepath.Join(tmp, "executable")
		cmd := exec.Command("go", "build", "-trimpath", "-buildvcs=false", "-o", *bin, ".")
		cmd.Dir = *dir
		cmd.Env = append(os.Environ(), "CGO_ENABLED=0", "GOOS="+*target, "GOARCH="+*arch, "GOWORK=off")
		cmd.Stderr = os.Stderr
		if err = cmd.Run(); err != nil {
			return fmt.Errorf("build plugin: %w", err)
		}
	}
	staging := filepath.Join(tmp, "bundles")
	if err = writeBundle(staging, *bin, *key, meta); err != nil {
		return err
	}
	dirName := filepath.Join(staging, meta.ID, meta.Version)
	if err = writeZip(*out, dirName); err != nil {
		return err
	}
	raw, err := os.ReadFile(filepath.Join(dirName, "manifest.json"))
	if err != nil {
		return err
	}
	signature, err := os.ReadFile(filepath.Join(dirName, "manifest.sig"))
	if err != nil {
		return err
	}
	metaBytes, err := json.Marshal(struct {
		Manifest  []byte `json:"manifest"`
		Signature string `json:"signature"`
	}{raw, strings.TrimSpace(string(signature))})
	if err != nil {
		return err
	}
	return os.WriteFile(strings.TrimSuffix(*out, ".zip")+".manifest.json", metaBytes, 0644)
}

func supportedTarget(system, arch string) bool {
	return (system == "linux" || system == "darwin") && (arch == "amd64" || arch == "arm64")
}

func writeZip(path, dir string) error {
	tmp, err := os.CreateTemp(filepath.Dir(path), ".aether-release-*.zip")
	if err != nil {
		return err
	}
	defer os.Remove(tmp.Name())
	w := zip.NewWriter(tmp)
	for _, name := range []string{"manifest.json", "manifest.sig", "plugin"} {
		dest, e := w.Create(name)
		if e == nil {
			var input *os.File
			input, e = os.Open(filepath.Join(dir, name))
			if e == nil {
				_, e = io.Copy(dest, input)
				input.Close()
			}
		}
		if e != nil {
			tmp.Close()
			return e
		}
	}
	if err = errors.Join(w.Close(), tmp.Close()); err != nil {
		return err
	}
	return os.Rename(tmp.Name(), path)
}
