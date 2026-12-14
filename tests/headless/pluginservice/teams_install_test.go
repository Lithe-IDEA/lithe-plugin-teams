//go:build vivahead && lithevisual

package pluginservice

import (
	"archive/zip"
	"context"
	"encoding/json"
	"errors"
	"io"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/1lck/Lithe-IDEA/desktop/internal/core"
	"github.com/1lck/Lithe-IDEA/desktop/internal/plugininstall"
	"github.com/1lck/Lithe-IDEA/desktop/internal/plugintrust"
	"github.com/1lck/Lithe-IDEA/desktop/internal/store"
)

// Mutate a disposable copy of the actual artifact, never the installed tree.
func TestTeamsRejectIncompatiblePackage(t *testing.T) {
	src, err := zip.OpenReader(os.Getenv("TEAMS_ARCHIVE"))
	if err != nil {
		t.Fatal(err)
	}
	defer src.Close()
	path := filepath.Join(t.TempDir(), "incompatible.zip")
	output, err := os.Create(path)
	if err != nil {
		t.Fatal(err)
	}
	defer output.Close()
	dst := zip.NewWriter(output)
	for _, entry := range src.File {
		if !strings.HasSuffix(entry.Name, "/plugin.json") {
			if err := dst.Copy(entry); err != nil {
				t.Fatal(err)
			}
			continue
		}
		body, err := entry.Open()
		if err != nil {
			t.Fatal(err)
		}
		bytes, err := io.ReadAll(io.LimitReader(body, 1<<20))
		body.Close()
		if err != nil {
			t.Fatal(err)
		}
		var manifest map[string]any
		if err := json.Unmarshal(bytes, &manifest); err != nil {
			t.Fatal(err)
		}
		manifest["pluginAPIVersion"] = 999
		f, err := dst.Create(entry.Name)
		if err != nil {
			t.Fatal(err)
		}
		if err := json.NewEncoder(f).Encode(manifest); err != nil {
			t.Fatal(err)
		}
	}
	if err := dst.Close(); err != nil {
		t.Fatal(err)
	}
	if err := output.Sync(); err != nil {
		t.Fatal(err)
	}
	root := t.TempDir()
	service, err := Open(core.NewClient(), store.At(t.TempDir()), root)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(service.Host.StopAll)
	ctx, cancel := context.WithTimeout(t.Context(), 8*time.Second)
	defer cancel()
	plan, err := service.Installer.Prepare(ctx, plugininstall.Request{ArchivePath: path, Root: root, Source: plugintrust.Disk})
	var rejection *core.MarketplaceRejection
	if !errors.As(err, &rejection) || rejection.Code != "plugin.api.unsupported" || plan.Staging != "" {
		t.Fatalf("expected unsupported API rejection without an installable plan, got %v", err)
	}
	if len(service.Host.RunningPlugins()) != 0 {
		t.Fatal("invalid package started a program")
	}
	if _, err := os.Stat(filepath.Join(root, "io.github.mucheen.lithe-teams")); !os.IsNotExist(err) {
		t.Fatal("invalid package was installed")
	}
}
