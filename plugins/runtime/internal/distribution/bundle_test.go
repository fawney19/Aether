package distribution

import (
	"crypto/ed25519"
	"crypto/rand"
	"encoding/base64"
	"encoding/json"
	"strings"
	"testing"
)

func TestSignedProviderIntegration(t *testing.T) {
	public, private, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	for _, tc := range []struct{ name, id, kind, profile, native, want string }{
		{"historical Codex", "codex", "", "", "openai:responses", "codex"},
		{"historical Codex ID without Responses", "codex", "", "", "openai:chat", "custom"},
		{"historical third-party Responses", "relay", "", "", "openai:responses", "custom"},
		{"third-party Codex", "relay", "provider", "codex", "openai:responses", "codex"},
		{"explicit custom overrides legacy default", "codex", "provider", "custom", "openai:responses", "custom"},
		{"unknown kind", "relay", "theme", "custom", "openai:chat", ""},
		{"unknown profile", "relay", "provider", "other", "openai:chat", ""},
		{"Codex without Responses", "relay", "provider", "codex", "claude:messages", ""},
	} {
		t.Run(tc.name, func(t *testing.T) {
			m := Manifest{
				Integration: Integration{Kind: tc.kind, ProviderType: tc.profile},
				API:         1, ID: tc.id, Version: "1", Formats: []string{tc.native}, SHA256: strings.Repeat("0", 64),
			}
			data, err := json.Marshal(m)
			if err != nil {
				t.Fatal(err)
			}
			sig := base64.StdEncoding.EncodeToString(ed25519.Sign(private, data))
			got, err := VerifyManifest(data, []byte(sig), public, m.ID, m.Version)
			if tc.want == "" {
				if err == nil {
					t.Fatal("accepted invalid signed integration")
				}
				return
			}
			if err != nil {
				t.Fatal(err)
			}
			if got.Integration != m.Integration || got.Integration.Resolved(got.ID, got.Formats) != (Integration{Kind: "provider", ProviderType: tc.want}) {
				t.Fatalf("invalid provider integration: %+v", got)
			}
		})
	}
}

func TestSignedHTTPContract(t *testing.T) {
	public, private, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	for _, tc := range []struct {
		name  string
		auth  *Auth
		caps  *Features
		valid bool
	}{
		{"legacy", nil, nil, true},
		{"standard", &Auth{Profile: "api_key"}, &Features{Stream: true}, true},
		{"wrong account profile", &Auth{Profile: "codex_oauth"}, nil, false},
		{"stream disabled", nil, &Features{}, false},
		{"unsupported websocket", nil, &Features{Stream: true, WebSocket: true}, false},
		{"unsupported discovery", nil, &Features{Stream: true, ModelDiscovery: true}, false},
		{"unsupported quota", nil, &Features{Stream: true, QuotaQuery: true}, false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			m := Manifest{
				API: 1, ID: "relay", Version: "1.0.0", OS: "linux", Arch: "amd64",
				Integration: Integration{Kind: "provider", ProviderType: "custom"},
				Formats:     []string{"gemini:generate_content"}, Auth: tc.auth, Capabilities: tc.caps, SHA256: strings.Repeat("0", 64),
			}
			data, err := json.Marshal(m)
			if err != nil {
				t.Fatal(err)
			}
			sig := base64.StdEncoding.EncodeToString(ed25519.Sign(private, data))
			_, err = VerifyManifest(data, []byte(sig), public, m.ID, m.Version)
			if (err == nil) != tc.valid {
				t.Fatalf("valid = %v, got %v", tc.valid, err)
			}
		})
	}
}
