package distribution

import (
	"bytes"
	"crypto/ed25519"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"maps"
	"os"
	"strings"
)

type Trust struct {
	Default ed25519.PublicKey
	authors map[string]ed25519.PublicKey
}

func (t Trust) Key(id string) ed25519.PublicKey {
	if key, ok := t.authors[id]; ok {
		return key
	}
	return t.Default
}

func publicKey(text string) (ed25519.PublicKey, error) {
	raw, err := base64.StdEncoding.DecodeString(strings.TrimSpace(text))
	if err != nil || len(raw) != ed25519.PublicKeySize {
		return nil, errors.New("invalid Base64 Ed25519 public key")
	}
	return raw, nil
}

// WithAuthor adds a public key while respecting an existing ID-specific pin.
func (t Trust) WithAuthor(id, encoded string) (Trust, error) {
	key, err := publicKey(encoded)
	if err != nil {
		return t, err
	}
	if prev, ok := t.authors[id]; ok && !bytes.Equal(prev, key) {
		return t, errors.New("plugin publisher conflicts with pinned key")
	}
	t.authors = maps.Clone(t.authors)
	if t.authors == nil {
		t.authors = make(map[string]ed25519.PublicKey)
	}
	t.authors[id] = key
	return t, nil
}

func LoadTrust(defaultKey, path string) (Trust, error) {
	if defaultKey == "" {
		return Trust{}, errors.New("AETHER_PLUGIN_PUBLIC_KEY is required")
	}
	return LoadHostTrust(defaultKey, path)
}

func LoadHostTrust(defaultKey, path string) (Trust, error) {
	var t Trust
	if defaultKey != "" {
		key, err := publicKey(defaultKey)
		if err != nil {
			return t, fmt.Errorf("AETHER_PLUGIN_PUBLIC_KEY: %w", err)
		}
		t.Default = key
	}
	if path == "" {
		return t, nil
	}
	raw, err := os.ReadFile(path)
	if err != nil {
		return t, err
	}
	var pins map[string]string
	if err = json.Unmarshal(raw, &pins); err != nil || pins == nil {
		return t, errors.New("invalid AETHER_PLUGIN_TRUST_FILE: expected an ID-to-key object")
	}
	t.authors = map[string]ed25519.PublicKey{}
	for id, text := range pins {
		if !ValidID.MatchString(id) {
			return t, fmt.Errorf("invalid plugin ID %q in trust file", id)
		}
		key, err := publicKey(text)
		if err != nil {
			return t, fmt.Errorf("invalid signer for %s: %w", id, err)
		}
		t.authors[id] = key
	}
	return t, nil
}
