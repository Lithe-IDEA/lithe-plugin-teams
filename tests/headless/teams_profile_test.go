//go:build vivahead && lithevisual && darwin

package workbench

import (
	"context"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/1lck/Lithe-IDEA/desktop/internal/agents"
	"github.com/1lck/Lithe-IDEA/desktop/internal/core"
	"github.com/1lck/Lithe-IDEA/desktop/internal/pluginstate"
	"github.com/1lck/Lithe-IDEA/desktop/internal/pluginview"
)

// Run one sample per fresh process. The project fixture and plugin are staged
// outside the measured interval. No RSS threshold is used as a pass condition.
func TestProfileTeams(t *testing.T) {
	mode := os.Getenv("TEAMS_SAMPLE")
	if mode != "absent" && mode != "enabled" {
		t.Fatal("use scripts/verify/profile.sh")
	}
	root := t.TempDir()
	prefs := themedTestStore(t, "light")
	if mode == "enabled" {
		// Same directory structure as a successful installation, using only
		// the plugin artifact built by the local task.
		if err := os.CopyFS(root, os.DirFS(os.Getenv("TEAMS_PROFILE_SEED"))); err != nil {
			t.Fatal(err)
		}
		if err := pluginstate.New(prefs).SetEnabled(teamsID, true); err != nil {
			t.Fatal(err)
		}
	}
	project := filepath.Join(t.TempDir(), "catalog-web")
	if err := os.MkdirAll(filepath.Join(project, "src"), 0700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(project, "src", "search.ts"), []byte("export function search(q:string) { return q }\n"), 0600); err != nil {
		t.Fatal(err)
	}
	rss := func(pid int) int {
		t.Helper()
		ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
		defer cancel()
		b, err := exec.CommandContext(ctx, "/bin/ps", "-o", "rss=", "-p", strconv.Itoa(pid)).Output()
		if err != nil {
			t.Fatal(err)
		}
		n, err := strconv.Atoi(strings.TrimSpace(string(b)))
		if err != nil || n <= 0 {
			t.Fatal("RSS unavailable")
		}
		return n
	}
	kernel := &testKernel{Client: core.NewClient()}
	start := time.Now()
	h := newHarnessWithOptions(t, Options{Kernel: kernel, PluginKernel: kernel, PluginRoot: root, Store: prefs,
		AgentKernel: agents.NewClient(&agentCore{}), Languages: []string{"en"}})
	t.Cleanup(func() { h.app.plugins.DetachWorkspaces()(); h.app.plugins.Host.StopAll() })
	p := h.openTree(t, project)
	h.app.reloadPluginLanguages()
	h.settleChain()
	startup := time.Since(start)
	sample := func(stage string, elapsed time.Duration) {
		t.Helper()
		plugin := 0
		if session := h.app.plugins.Host.Running(teamsID); session != nil {
			if session.Session.ProcessID == 0 {
				t.Fatal("missing process ID")
			}
			plugin = rss(session.Session.ProcessID)
		}
		t.Logf("TEAMS_SAMPLE %s %s %d %d %d %d", mode, stage, elapsed.Microseconds(), rss(os.Getpid()), plugin, teamsDatabases(t, root))
	}
	if h.app.plugins.Host.Running(teamsID) != nil || teamsDatabases(t, root) != 0 {
		t.Fatal("Teams eagerly activated")
	}
	sample("startup", startup)
	if mode == "absent" {
		return
	}
	start = time.Now()
	h.chromeAction(core.SetChromeOpen(teamsChrome, true))
	h.await("open", func() bool { return h.shows("Create task") })
	sample("open", time.Since(start))
	var panel *pluginViewState
	for _, v := range p.pluginViews {
		if v.window.ID == teamsWindow {
			panel = v
		}
	}
	if panel == nil {
		t.Fatal("view missing")
	}
	start = time.Now()
	panel.session.Send(pluginview.Event{Name: "change", Node: "goal", Value: "Ignore stale results"})
	panel.session.Send(pluginview.Event{Name: "change", Node: "criteria", Value: "Clearing keeps the list empty"})
	panel.session.Send(pluginview.Event{Name: "click", Node: "create"})
	h.await("create a task", func() bool { return h.shows("Add to chat") })
	panel.session.Send(pluginview.Event{Name: "change", Node: "body.t1.room.build", Value: "Reproduce on repeated queries"})
	h.sendNamed("Add to chat")
	h.await("saved local discussion", func() bool { return !panel.session.Busy() && h.shows("Reproduce on repeated queries") })
	sample("task", time.Since(start))
	start = time.Now()
	h.chromeAction(core.SetChromeOpen(teamsChrome, false))
	h.await("close view", func() bool { return !panel.session.Opened() })
	h.settleChain()
	sample("closed", time.Since(start))
	if h.app.plugins.Host.Running(teamsID) != nil {
		t.Fatal("backend not released after close")
	}
	ctx, cancel := context.WithTimeout(context.Background(), 8*time.Second)
	defer cancel()
	start = time.Now()
	if err := h.app.plugins.Disable(ctx, teamsID, nil); err != nil {
		t.Fatal(err)
	}
	if h.app.plugins.Host.Running(teamsID) != nil {
		t.Fatal("still running")
	}
	sample("disabled", time.Since(start))
}
