//go:build vivahead && lithevisual

package logwindow

import (
	"context"
	"encoding/json"
	"os"
	"path/filepath"
	"sync"
	"testing"
	"time"

	"github.com/1lck/Lithe-IDEA/desktop/internal/core"
	"github.com/1lck/Lithe-IDEA/desktop/internal/i18n"
	"github.com/1lck/Lithe-IDEA/desktop/internal/logstore"
	"github.com/vivaui/viva/headless"
)

// Feed the preceding real backend session's captured facts into the production
// encoder and writer. This process never reads the user's logs or preferences.
type teamsSessionFacts struct {
	*core.Client
	mu   sync.Mutex
	rows []core.CoreEvent
}

func (k *teamsSessionFacts) DrainCoreEvents(_ context.Context) (core.CoreEvents, error) {
	k.mu.Lock()
	defer k.mu.Unlock()
	result := core.CoreEvents{Events: k.rows}
	k.rows = nil
	return result, nil
}

func TestTeamsLogWindow(t *testing.T) {
	out := os.Getenv("LITHE_VISUAL_OUTPUT_DIR")
	readTeamsLog(t, out, "plugin-events.json", "plugin-logs.png", 2, 2)
	readTeamsLog(t, out, "file-check-events.json", "file-check-logs.png", 0, 5)
	readTeamsLog(t, out, "discussion-events.json", "discussion-logs.png", 0, 5)
}

func readTeamsLog(t *testing.T, out, events, image string, expectedErrors, expectedWarnings int) {
	t.Helper()
	data, err := os.ReadFile(filepath.Join(out, events))
	if err != nil {
		t.Fatal(err)
	}
	k := &teamsSessionFacts{Client: core.NewClient()}
	if err := json.Unmarshal(data, &k.rows); err != nil {
		t.Fatal(err)
	}
	count := len(k.rows)
	if count < 5 {
		t.Fatal("missing captured events")
	}
	channel := k.rows[0].Channel
	logs, err := logstore.Open(logstore.Options{Dir: t.TempDir(), Version: "0.1.0", Kernel: k})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(logs.Close)
	if err := logs.Flush(); err != nil {
		t.Fatal(err)
	}
	ctx, cancel := context.WithTimeout(context.Background(), 8*time.Second)
	defer cancel()
	query := logstore.Query{Session: "current", ChannelPrefixes: []string{channel}}
	results, err := logs.QueryWindow(ctx, query)
	if err != nil {
		t.Fatal(err)
	}
	if len(results.Result.Records) != count || results.Rejected != 0 || results.Dropped != 0 || results.WriteFailures != 0 {
		t.Fatalf("stored %d of %d, rejected=%d dropped=%d failures=%d", len(results.Result.Records), count, results.Rejected, results.Dropped, results.WriteFailures)
	}
	levels := map[core.LogLevel]int{}
	for _, record := range results.Result.Records {
		if record.Channel != channel {
			t.Fatal("event routed outside plugin channel")
		}
		levels[record.Level]++
	}
	t.Logf("plugin channel %s, levels: %v", channel, levels)
	if levels[core.LevelInfo] < 1 || levels[core.LevelError] != expectedErrors || levels[core.LevelWarn] != expectedWarnings {
		t.Fatalf("unexpected outcome counts %v", levels)
	}
	fixture := newExportFixture(t)
	model := fixture.model
	model.started = true
	model.follows = false
	model.applyCollection(query, results)
	controller := NewController(WindowOptions{Text: func() *i18n.Messages { return i18n.For(i18n.Chinese) }})
	w := newWindow(controller, model)
	model.opts.Wake = w.inv.Invalidate
	session, err := headless.Open(w.config(), nil, headless.Options{})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(session.Close)
	if err := session.Screenshot(filepath.Join(out, image)); err != nil {
		t.Fatal(err)
	}
}
