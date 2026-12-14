package main

import (
	"archive/zip"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/url"
	"os"
	"strings"
	"time"
)

func publish(args []string) error {
	flags := flag.NewFlagSet("publish", flag.ContinueOnError)
	registry := flags.String("registry", "", "registry base URL")
	bundle := flags.String("bundle", "", "signed platform ZIP")
	if err := flags.Parse(args); err != nil {
		return err
	}
	base, err := url.Parse(*registry)
	if err != nil || flags.NArg() != 0 || *bundle == "" || base.Hostname() == "" || base.User != nil || base.Fragment != "" || base.RawQuery != "" {
		return errors.New("publish requires -registry and -bundle")
	}
	localhost := strings.EqualFold(base.Hostname(), "localhost") || net.ParseIP(base.Hostname()).IsLoopback()
	if base.Scheme != "https" && !(base.Scheme == "http" && localhost) {
		return errors.New("use HTTPS for publishing, or HTTP on a loopback registry")
	}
	token := os.Getenv("AETHER_PLUGIN_REGISTRY_PUBLISH_TOKEN")
	if strings.TrimSpace(token) == "" {
		return errors.New("set AETHER_PLUGIN_REGISTRY_PUBLISH_TOKEN")
	}
	file, err := os.Open(*bundle)
	if err != nil {
		return err
	}
	defer file.Close()
	stat, err := file.Stat()
	if err != nil {
		return err
	}
	z, err := zip.NewReader(file, stat.Size())
	if err != nil {
		return err
	}
	item, err := z.Open("manifest.json")
	if err != nil {
		return err
	}
	data, err := io.ReadAll(io.LimitReader(item, 64*1024+1))
	item.Close()
	var meta manifest
	if err != nil || len(data) > 64*1024 || json.Unmarshal(data, &meta) != nil || meta.API != 1 || !safeID.MatchString(meta.ID) || !safeVersion.MatchString(meta.Version) || !supportedTarget(meta.OS, meta.Arch) {
		return errors.New("invalid platform manifest in bundle")
	}
	target := base.JoinPath("v1", "packages", meta.ID, meta.Version, meta.OS, meta.Arch)
	req, err := http.NewRequest(http.MethodPut, target.String(), file)
	if err != nil {
		return err
	}
	req.ContentLength = stat.Size()
	req.Header.Set("Authorization", "Bearer "+token)
	req.Header.Set("Content-Type", "application/zip")
	client := http.Client{Timeout: 3 * time.Minute, CheckRedirect: func(_ *http.Request, _ []*http.Request) error { return http.ErrUseLastResponse }}
	response, err := client.Do(req)
	if err != nil {
		return err
	}
	defer response.Body.Close()
	if response.StatusCode < 200 || response.StatusCode >= 300 {
		return fmt.Errorf("registry rejected %s %s (%s/%s): %s", meta.ID, meta.Version, meta.OS, meta.Arch, response.Status)
	}
	fmt.Println("Published", meta.ID, meta.Version, meta.OS+"/"+meta.Arch)
	return nil
}
