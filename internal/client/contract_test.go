package client

import (
	"encoding/json"
	"os"
	"path/filepath"
	"testing"
)

// contractFile is the CLI's consumer contract, checked by the gateway repo.
var contractFile = filepath.Join("..", "..", "contract", "gateway-operations.json")

type contractDoc struct {
	Consumer     string      `json:"consumer"`
	Repository   string      `json:"repository"`
	Instructions string      `json:"instructions"`
	Operations   []Operation `json:"operations"`
}

func renderContract() ([]byte, error) {
	doc := contractDoc{
		Consumer:   "whagons-cli",
		Repository: "Whagons-International/whagons-cli",
		Instructions: "Every released whagons CLI calls these /api/v1 operations. Keep them backward compatible " +
			"(add optional fields only). Removing or changing one needs /api/v2 and a CLI release first. " +
			"Regenerate with: UPDATE_CONTRACT=1 go test ./internal/client -run TestContractFile",
		Operations: Operations,
	}
	data, err := json.MarshalIndent(doc, "", "  ")
	return append(data, '\n'), err
}

func TestContractFile(t *testing.T) {
	want, err := renderContract()
	if err != nil {
		t.Fatal(err)
	}
	if os.Getenv("UPDATE_CONTRACT") != "" {
		if err := os.WriteFile(contractFile, want, 0o644); err != nil {
			t.Fatal(err)
		}
	}
	got, err := os.ReadFile(contractFile)
	if err != nil {
		t.Fatalf("read %s: %v (run UPDATE_CONTRACT=1 go test ./internal/client -run TestContractFile)", contractFile, err)
	}
	if string(got) != string(want) {
		t.Fatalf("%s is out of date with client.Operations; run UPDATE_CONTRACT=1 go test ./internal/client -run TestContractFile and send the new file to the gateway repo (contracts/consumers/whagons-cli.json)", contractFile)
	}
}

func TestMatchOperation(t *testing.T) {
	cases := []struct {
		method, path string
		want         string
		ok           bool
	}{
		{"GET", "/api/v1/functions/tasks.create", "/api/v1/functions/{path}", true},
		{"get", "/api/v1/tasks", "/api/v1/tasks", true},
		{"POST", "/api/v1/cli/login/token", "/api/v1/cli/login/token", true},
		{"PUT", "/api/v1/tasks", "", false},
		{"GET", "/api/v1/functions/a/b", "", false},
	}
	for _, tc := range cases {
		op, ok := MatchOperation(tc.method, tc.path)
		if ok != tc.ok || op.Path != tc.want {
			t.Errorf("%s %s = %q %v, want %q %v", tc.method, tc.path, op.Path, ok, tc.want, tc.ok)
		}
	}
}
