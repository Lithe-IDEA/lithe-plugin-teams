//go:build vivahead && lithevisual

// This file lives with the independent plugin and is compiled only by its test overlay.
package workbench

import (
	"context"
	"crypto/sha256"
	"encoding/json"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/1lck/Lithe-IDEA/desktop/internal/agents"
	"github.com/1lck/Lithe-IDEA/desktop/internal/core"
	"github.com/1lck/Lithe-IDEA/desktop/internal/editorview"
	"github.com/1lck/Lithe-IDEA/desktop/internal/i18n"
	"github.com/1lck/Lithe-IDEA/desktop/internal/plugininstall"
	"github.com/1lck/Lithe-IDEA/desktop/internal/pluginservice"
	"github.com/1lck/Lithe-IDEA/desktop/internal/pluginstate"
	"github.com/1lck/Lithe-IDEA/desktop/internal/plugintrust"
	"github.com/1lck/Lithe-IDEA/desktop/internal/store"
	"github.com/vivaui/viva/app"
	"github.com/vivaui/viva/gfx"
	"github.com/vivaui/viva/headless"
)

const teamsID = "io.github.mucheen.lithe-teams"
const teamsWindow = teamsID + ".panel"
const teamsChrome = pluginItemPrefix + teamsWindow

func teamsHash(t *testing.T, dir string) string {
	t.Helper()
	hash := sha256.New()
	err := filepath.WalkDir(dir, func(path string, d fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if d.IsDir() {
			return nil
		}
		data, err := os.ReadFile(path)
		if err != nil {
			return err
		}
		fmt.Fprintf(hash, "%s %x\n", strings.TrimPrefix(path, dir), sha256.Sum256(data))
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	return fmt.Sprintf("%x", hash.Sum(nil))
}

func teamsDatabases(t *testing.T, dir string) int {
	t.Helper()
	count := 0
	err := filepath.WalkDir(dir, func(path string, d fs.DirEntry, err error) error {
		if err == nil && d.Name() == "teams.sqlite3" {
			count++
		}
		return err
	})
	if err != nil {
		t.Fatal(err)
	}
	return count
}

func TestTeamsWorkbench(t *testing.T) {
	runTeamsWorkbench(t, "workbench")
}

func TestTeamsCollaborationFiles(t *testing.T) {
	runTeamsWorkbench(t, "files")
}

func TestTeamsFreeCollaboration(t *testing.T) {
	runTeamsWorkbench(t, "workspace")
}

func TestTeamsDiscussion(t *testing.T) {
	runTeamsWorkbench(t, "discussion")
}

func runTeamsWorkbench(t *testing.T, scenario string) {
	t.Helper()
	for _, look := range []struct{ theme, language string }{{"light", "en"}, {"dark", "zh-Hans"}} {
		t.Run(look.theme+"-"+look.language, func(t *testing.T) {
			local := func(en, zh string) string {
				if look.language == "en" {
					return en
				}
				return zh
			}
			out := os.Getenv("LITHE_VISUAL_OUTPUT_DIR")
			root := t.TempDir()
			prefs := store.At(t.TempDir())
			if err := prefs.Save(settingsFile, settings{Theme: themeChoice(look.theme), Language: look.language, DisableAutoSave: true}); err != nil {
				t.Fatal(err)
			}
			kernel := &testKernel{Client: core.NewClient()}
			s, err := pluginservice.Open(kernel, prefs, root)
			if err != nil {
				t.Fatal(err)
			}
			ctx, cancel := context.WithTimeout(context.Background(), 12*time.Second)
			defer cancel()
			plan, err := s.Installer.Prepare(ctx, plugininstall.Request{ArchivePath: os.Getenv("TEAMS_ARCHIVE"), Root: root, Source: plugintrust.Disk})
			if err != nil {
				t.Fatalf("prepare: %v", err)
			}
			permissions := slices.Clone(plan.Review.Permissions)
			slices.Sort(permissions)
			if !plan.NeedsApproval() || plan.ID != teamsID || plan.Source != plugintrust.Disk || len(plan.Review.Programs) != 1 ||
				!slices.Equal(permissions, []string{"backend.launch", "documents.read", "editor.open", "ui.contribute", "workspace.metadata"}) {
				t.Fatalf("install review %s %v %s", plan.ID, permissions, plan.Review.Programs)
			}
			t.Logf("installation: %s %s %s %s", plan.ID, plan.Version, plan.Source, plan.Review.Programs)
			installed, err := s.Installer.Commit(plan)
			if err != nil {
				t.Fatal(err)
			}
			baseline := teamsHash(t, installed.Path)
			if err := pluginstate.New(prefs).SetEnabled(teamsID, true); err != nil {
				t.Fatal(err)
			}
			fake := &agentCore{answers: map[string]string{"agents.start": "{\"session\":\"s1\"}", "agents.prompt": "{\"turn\":8}"}}
			var pixels *headless.Session
			h := newHarnessWithDriver(t, Options{Kernel: kernel, PluginKernel: kernel, PluginRoot: root, Store: prefs,
				AgentKernel: agents.NewClient(fake), Languages: []string{look.language}}, func(config app.Config) (*app.Driver, func(), error) {
				config.Width, config.Height = 1440, 960
				var err error
				pixels, err = headless.Open(config, nil, headless.Options{})
				if err != nil {
					return nil, nil, err
				}
				return pixels.Driver(), pixels.Close, nil
			})
			a := h.app
			t.Cleanup(func() {
				if a.plugins != nil {
					a.plugins.DetachWorkspaces()()
					a.plugins.Host.StopAll()
				}
				if digest := teamsHash(t, installed.Path); digest != baseline {
					t.Errorf("package changed: %s => %s", baseline, digest)
				}
				t.Logf("read-only package: %s", baseline)
			})
			projectDir := filepath.Join(t.TempDir(), "catalog-web")
			if err := os.Mkdir(projectDir, 0700); err != nil {
				t.Fatal(err)
			}
			p := h.openTree(t, projectDir)
			a.reloadPluginLanguages()
			h.settleChain()
			src := "async function search(q: string) {\n  if (!q) return show([])\n  const rows = await find(q)\n  show(rows)\n}\n"
			var d *document
			if scenario != "workspace" {
				d = openAgentContextFile(t, h, "src/search.ts", src)
				if !d.view.SetSelection(0, len(src)-1) {
					t.Fatal("selection failed")
				}
			}
			agent := sampleAgentConversation().agent
			agent.PluginID, agent.Tool, agent.Modes = teamsID, "fixture", []string{"native"}
			agent.DisplayName = local("Demo Agent", "示例 Agent")
			a.agentsView.catalog = []agents.CatalogAgent{agent}
			a.agentsView.pumping = true
			a.toolchainResolve = func(context.Context, string, string, string, string) (core.ToolchainSelection, error) {
				return core.ToolchainSelection{Executable: "fixture"}, nil
			}
			shot := func(name string) {
				t.Helper()
				if err := h.driver.Move(560, 240); err != nil {
					t.Fatal(err)
				}
				h.redraw()
				h.settleChain()
				if err := pixels.Screenshot(filepath.Join(out, name+"-"+look.theme+"-"+look.language+".png")); err != nil {
					t.Fatal(err)
				}
			}
			if len(a.plugins.Host.RunningPlugins()) != 0 || teamsDatabases(t, root) != 0 {
				t.Fatal("activated before opening")
			}
			if scenario == "workbench" {
				shot("idle")
			}
			drainCtx, endDrain := context.WithTimeout(context.Background(), 4*time.Second)
			_, err = kernel.DrainCoreEvents(drainCtx)
			endDrain()
			if err != nil {
				t.Fatal(err)
			}
			getView := func() *pluginViewState {
				for _, v := range p.pluginViews {
					if v.window.ID == teamsWindow {
						return v
					}
				}
				return nil
			}
			wait := func(label string) {
				t.Helper()
				h.awaitWithin(10*time.Second, label, func() bool {
					if v := getView(); v != nil && v.session.Err() != nil {
						t.Fatalf("waiting for %s: %v", label, v.session.Err())
					}
					return h.shows(label)
				})
			}
			idle := func() {
				t.Helper()
				h.awaitWithin(8*time.Second, "view idle", func() bool {
					v := getView()
					if v == nil {
						return false
					}
					if err := v.session.Err(); err != nil {
						t.Fatal(err)
					}
					return !v.session.Busy()
				})
			}
			click := func(en, zh string) {
				t.Helper()
				h.sendNamed(local(en, zh))
				idle()
			}
			// The empty-state instructions also mention the button by name.
			// Only a live prompt with an actionable control is a preview.
			waitDraft := func() {
				t.Helper()
				h.await("draft preview", func() bool {
					_, ok := h.findPageHit(local("Open draft", "打开草稿"))
					return ok && len(a.prompts.queue) > 0
				})
			}
			assign := func(review bool) {
				t.Helper()
				click("Assign one", "交给一人")
				slot := 0
				if review {
					slot = 1
					click("Choose Demo Agent · Reviewer", "选择 示例 Agent · 负责审查")
				} else {
					click("Choose Demo Agent · Builder", "选择 示例 Agent · 负责实现")
				}
				click("Include task", "附任务背景")
				wait(local("Preview draft", "预览交办"))
				view := getView()
				if view.pair == nil || view.pair.targets[0] == view.pair.targets[1] {
					t.Fatal("one provider must have two independent slots")
				}
				click("Preview draft", "预览交办")
				waitDraft()
				if len(a.prompts.queue) != 1 || !a.prompts.queue[0].fixed || !strings.Contains(a.prompts.queue[0].text, local("Builder", "实现")) && !review {
					t.Fatal("wrong draft or unlocked destination")
				}
				rendered, err := json.Marshal(view.session.View())
				if err != nil || !strings.Contains(string(rendered), view.pair.targets[slot]) {
					t.Fatal("the chosen participant was lost")
				}
			}
			fill := func(label, value string) {
				t.Helper()
				h.sendNamed(label)
				if err := h.driver.Type(value); err != nil {
					t.Fatal(err)
				}
				if err := h.driver.Key(gfx.KeyEnter, 0); err != nil {
					t.Fatal(err)
				}
				h.settle()
				h.await("field returned", func() bool { return getView() != nil && !getView().session.Busy() })
				if err := getView().session.Err(); err != nil {
					t.Fatal(err)
				}
			}
			h.chromeAction(core.SetChromeOpen(teamsChrome, true))
			wait(local("Create task", "创建任务"))
			if a.plugins.Host.Running(teamsID) == nil || teamsDatabases(t, root) != 1 {
				t.Fatal("expected one backend and one database")
			}
			if scenario == "workbench" {
				shot("create")
			}
			channel := a.plugins.Host.Running(teamsID).Session.Channel
			var captured []core.CoreEvent
			secret := local("Keep the public API unchanged", "保留现有接口签名")
			collect := func(stage string) []core.CoreEvent {
				t.Helper()
				logctx, done := context.WithTimeout(context.Background(), 4*time.Second)
				defer done()
				logs, err := kernel.DrainCoreEvents(logctx)
				if err != nil || logs.Dropped != 0 {
					t.Fatalf("diagnostics: %v dropped %d", err, logs.Dropped)
				}
				var matching []core.CoreEvent
				for _, ev := range logs.Events {
					if ev.Channel != channel {
						continue
					}
					encoded, err := json.Marshal(ev)
					if err != nil {
						t.Fatal(err)
					}
					for _, private := range []string{root, "search.ts", "回填", "stale search", secret, "await find"} {
						if strings.Contains(string(encoded), private) {
							t.Fatal("diagnostic contained user content")
						}
					}
					matching = append(matching, ev)
					captured = append(captured, ev)
					t.Logf("diagnostic stage=%s channel=%s event=%s level=%s operation=%v category=%v", stage, ev.Channel, ev.Event, ev.Level, ev.Fields["operation"], ev.Fields["code"])
				}
				return matching
			}
			if rows := collect("open"); len(rows) != 1 || rows[0].Level != "INFO" {
				t.Fatal("expected one successful open in plugin channel")
			}
			if scenario == "workspace" {
				fill(local("Goal", "目标"), local("Sort a list", "列表排序"))
				click("Create task", "创建任务")
				wait(local("Start collaboration", "开始自动协作"))
				wait(local("Free collaboration", "自由协作"))
				shot("free-start")
				click("Specific file", "指定文件")
				wait(local("Link active file", "关联当前文件"))
				if h.shows(local("Start collaboration", "开始自动协作")) {
					t.Fatal("a missing file silently granted workspace mode")
				}
				click("Free collaboration", "自由协作")
				wait(local("Start collaboration", "开始自动协作"))
				note := local("Write quicksort", "写一个快速排序算法")
				h.sendNamed(local("Message", "消息"))
				if err := h.driver.Type(note); err != nil {
					t.Fatal(err)
				}
				label := i18n.Shared(a.language(), "desktop.agents.relay.start")
				for attempt := 0; attempt < 2; attempt++ {
					click("Start collaboration", "开始自动协作")
					wait(label)
					if len(a.prompts.queue) != 1 {
						t.Fatal("missing native grant")
					}
					grant := a.prompts.queue[0]
					if !strings.Contains(grant.subject, local("Free collaboration", "自由协作")) || strings.Count(grant.text, note) != 1 || strings.Contains(grant.text, "src/search") || fake.count("agents.start") != 0 {
						t.Fatalf("incorrect grant %q %q", grant.subject, grant.text)
					}
					if attempt == 0 {
						shot("free-grant")
						h.clickShared("desktop.files.cancel")
						click("Back to task", "返回任务")
						wait(note)
					}
				}
				h.sendNamed(label)
				for i, answer := range []string{"Quick sort implementation", "PASS\nChecked the partition."} {
					h.awaitWithin(10*time.Second, "workspace session", func() bool {
						run := a.agentsView.activeRelay
						return run != nil && run.step.Step == i+1 && run.sessions[i] != nil
					})
					r := a.agentsView.activeRelay
					if r.document != nil || r.step.Scope != "workspace" || r.step.DocumentID != "" || strings.Contains(r.step.Text, "baseline") || strings.Count(r.step.Text, note) != 1 {
						t.Fatal("workspace run gained a file or repeated input")
					}
					if i == 1 && !strings.Contains(r.step.Text, "Quick sort implementation") {
						t.Fatal("reviewer never received the answer")
					}
					c := r.sessions[i]
					a.post(func(*App) { c.transcript.CanPrompt = true })
					h.awaitWithin(10*time.Second, "workspace answer", func() bool { return r.phase == relayAnswer && r.turn != 0 })
					fake.mu.Lock()
					fake.answers["agents.start"] = "{\"session\":\"s2\"}"
					fake.mu.Unlock()
					serial := uint64((i + 1) * 10)
					turn := r.turn
					entries := []agents.Entry{{Kind: agents.EntryUser, Serial: serial, Turn: turn, Text: r.step.Text}, {Kind: agents.EntryAssistant, Serial: serial + 1, Turn: turn, Text: answer}}
					raw, err := json.Marshal(map[string]any{"pages": []any{map[string]any{"reset": true, "revision": serial + 1, "rows": entries, "header": map[string]any{"canPrompt": true}}}})
					if err != nil {
						t.Fatal(err)
					}
					var update agents.ProjectionBatch
					if err = json.Unmarshal(raw, &update); err != nil {
						t.Fatal(err)
					}
					session := c.transcript.Session
					a.post(func(a *App) {
						applyAgentBatch(&a.agentsView, agents.EventBatch{Next: serial + 2, Events: []agents.SessionEvent{{Sequence: serial + 2, Session: session, Event: agents.Event{Kind: "turnEnded", Turn: turn, Reason: "completed"}}}, Projections: map[string]agents.ProjectionBatch{session: update}}, a.now())
					})
				}
				wait(local("Awaiting acceptance", "待你验收"))
				h.await("free run released", func() bool { return a.agentsView.activeRelay == nil })
				if fake.count("agents.start") != 2 || fake.count("agents.prompt") != 2 || h.shows(local("View diff", "查看差异")) {
					t.Fatal("unexpected run or file actions")
				}
				shot("free-result")
				click("Accept result", "验收结果")
				click("Confirm acceptance", "确认验收")
				wait(local("Result accepted", "已验收本次协作结果"))
				h.chromeAction(core.SetChromeOpen(teamsChrome, false))
				h.await("close workspace relay", func() bool { return getView() == nil })
				return
			}
			if scenario == "discussion" {
				fill(local("Goal", "目标"), local("Fix stale results", "修复搜索结果回填"))
				fill(local("Check", "验收"), local("Only the latest response", "只展示最新回复"))
				click("Specific file", "指定文件")
				wait(local("Link active file", "关联当前文件"))
				click("Link active file", "关联当前文件")
				click("Create task", "创建任务")
				wait(local("Start collaboration", "开始自动协作"))
				note := local("Write a quicksort algorithm", "写一个快速排序算法")
				typeNow := func(text string) {
					t.Helper()
					h.sendNamed(local("Message", "消息"))
					if err := h.driver.Type(text); err != nil {
						t.Fatal(err)
					}
				}
				typeNow(note)
				click("Add to chat", "加入讨论")
				wait(local("You · v0", "我 · v0"))
				if !h.shows(note) {
					t.Fatal("the first click lost the current input")
				}
				collect("posted")
				hint := local("Type a message or quote code first", "请先输入消息或引用选区")
				for i := 0; i < 3; i++ {
					click("Add to chat", "加入讨论")
					wait(hint)
					view, err := json.Marshal(getView().session.View())
					if err != nil || strings.Count(string(view), note) != 1 || len(a.prompts.queue) != 0 || fake.count("agents.start") != 0 {
						t.Fatal("a blank click must leave the existing message alone")
					}
				}
				shot("empty-add")
				typeNow("   ")
				click("Add to chat", "加入讨论")
				wait(hint)
				typeNow(local("Follow-up", "补充一条"))
				click("Add to chat", "加入讨论")
				wait(local("Follow-up", "补充一条"))
				if h.shows(hint) {
					t.Fatal("helper survived a successful post")
				}
				click("Free collaboration", "自由协作")
				wait(local("Start collaboration", "开始自动协作"))
				assign(true)
				draft := a.prompts.queue[0].text
				if !strings.Contains(draft, note) || !strings.Contains(draft, local("Fix stale results", "修复搜索结果回填")) ||
					strings.Contains(draft, "src/search.ts") || strings.Contains(draft, "await find") {
					t.Fatal("including the task in free mode must not restore a file")
				}
				h.clickShared("desktop.files.cancel")
				click("Back to editing", "返回编辑")
				click("Quote code", "引用选区")
				wait(local("Remove quote", "取消引用"))
				click("Add to chat", "加入讨论")
				wait(local("Code excerpt", "代码摘录"))
				if h.shows(local("Remove quote", "取消引用")) {
					t.Fatal("quote not consumed")
				}
				click("Details", "任务详情")
				click("Private chat with Demo Agent · Builder", "私聊 示例 Agent · 负责实现")
				wait(local("Save locally", "存到本地"))
				click("Save locally", "存到本地")
				wait(hint)
				if h.shows(note) || len(a.prompts.queue) != 0 || fake.count("agents.prompt") != 0 {
					t.Fatal("empty private save leaked data or sent a prompt")
				}
				rows := collect("message-input")
				empty := 0
				for _, r := range rows {
					if r.Level == "ERROR" {
						t.Fatal("expected input guidance, not a failed plugin call")
					}
					if r.Level == "WARN" && r.Fields["code"] == "teams.emptyMessage" {
						empty++
					}
				}
				if empty != 5 {
					t.Fatalf("expected five empty-submit checks, got %d", empty)
				}
				if look.language == "en" {
					data, err := json.Marshal(captured)
					if err != nil {
						t.Fatal(err)
					}
					if err = os.WriteFile(filepath.Join(out, "discussion-events.json"), data, 0600); err != nil {
						t.Fatal(err)
					}
				}
				h.chromeAction(core.SetChromeOpen(teamsChrome, false))
				h.await("close discussion", func() bool { return getView() == nil })
				return
			}
			if scenario == "files" {
				fill(local("Goal", "目标"), local("Fix stale results", "修复搜索结果回填"))
				fill(local("Check", "验收"), local("Last request wins", "只展示最后一次回复"))
				click("Specific file", "指定文件")
				wait(local("Link active file", "关联当前文件"))
				click("Link active file", "关联当前文件")
				click("Create task", "创建任务")
				wait(local("Start collaboration", "开始自动协作"))
				collect("linked")
				check := func(en, zh, category string) {
					t.Helper()
					click(en, zh)
					if len(a.prompts.queue) != 0 || a.agentsView.activeRelay != nil || fake.count("agents.start") != 0 || fake.count("agents.prompt") != 0 {
						t.Fatal("blocked file advanced the collaboration")
					}
					rows := collect("file-block")
					if len(rows) != 1 || rows[0].Level != "WARN" || rows[0].Fields["code"] != category {
						t.Fatalf("expected one controlled warning for %s, got %v", category, rows)
					}
				}
				edit := func(content string) {
					t.Helper()
					if !d.view.ApplyTextChange(editorview.PrepareTextChange(d.view.TextSnapshot(), content, 0)) {
						t.Fatal("edit failed")
					}
					h.redraw()
					h.settleChain()
				}
				save := func() {
					t.Helper()
					a.saveDocument(p, d.id)
					h.awaitWithin(6*time.Second, "save file", func() bool { return !d.dirty() })
					h.settleChain()
				}
				revised := "// edited locally\n" + src
				edit(revised)
				check("Start collaboration", "开始自动协作", "teams.unsaved")
				wait(local("unsaved changes", "有未保存的修改"))
				wait(local("Recheck file", "重新检查文件"))
				if !d.dirty() || documentText(d) != revised || !h.shows("src/search.ts") {
					t.Fatal("lost unsaved edits or linked file")
				}
				if data, e := os.ReadFile(d.path); e != nil || string(data) != src {
					t.Fatal("auto-start wrote the file")
				}
				shot("unsaved")
				other := openAgentContextFile(t, h, "src/other.ts", "unrelated")
				a.selectDocument(p, other.id)
				h.redraw()
				check("Recheck file", "重新检查文件", "teams.otherFile")
				wait(local("Switch to", "请切换到"))
				a.selectDocument(p, d.id)
				h.redraw()
				save()
				check("Recheck file", "重新检查文件", "teams.newRevision")
				wait(local("Capture and preview", "记录新版本并预览"))
				if !h.shows("v0") {
					t.Fatal("a preview changed the recorded version")
				}
				shot("new-revision")
				edit("// saved again\n" + revised)
				save()
				check("Capture and preview", "记录新版本并预览", "teams.newRevision")
				if !h.shows("v0") {
					t.Fatal("a stale click captured a later edit")
				}
				click("Capture and preview", "记录新版本并预览")
				wait(i18n.Shared(a.language(), "desktop.agents.relay.start"))
				if len(a.prompts.queue) != 1 || !strings.Contains(a.prompts.queue[0].text, "saved again") || fake.count("agents.start") != 0 || fake.count("agents.prompt") != 0 {
					t.Fatal("the latest revision was not offered for explicit consent")
				}
				rows := collect("file-recovered")
				if len(rows) != 1 || rows[0].Level != "WARN" || rows[0].Event != "plugins.operation.recovery_finished" || rows[0].Fields["code"] != "teams.newRevision" {
					t.Fatalf("expected a file recovery diagnostic, got %v", rows)
				}
				h.clickShared("desktop.files.cancel")
				click("Back to task", "返回任务")
				wait(local("Start collaboration", "开始自动协作"))
				if !h.shows("v1") || len(a.prompts.queue) != 0 || a.agentsView.activeRelay != nil || fake.count("agents.start") != 0 {
					t.Fatal("a cancelled preview should leave just one captured revision")
				}
				if look.language == "en" {
					data, err := json.Marshal(captured)
					if err != nil {
						t.Fatal(err)
					}
					if err = os.WriteFile(filepath.Join(out, "file-check-events.json"), data, 0600); err != nil {
						t.Fatal(err)
					}
				}
				h.chromeAction(core.SetChromeOpen(teamsChrome, false))
				h.await("close file checks", func() bool { return getView() == nil })
				return
			}
			h.sendNamed(local("Create task", "创建任务"))
			h.await("validation rejected empty task", func() bool { return getView().session.Err() != nil })
			if rows := collect("bad-input"); len(rows) != 1 || rows[0].Level != "ERROR" || rows[0].Fields["code"] != "teams.input" {
				t.Fatal("invalid task was not logged exactly once")
			}
			goal := local("Ignore stale search results", "修复搜索结果回填")
			fill(local("Goal", "目标"), goal)
			if len(collect("change")) != 0 {
				t.Fatal("high frequency success emitted a log")
			}
			fill(local("Check", "验收"), local("Clearing the field keeps results empty", "清空后旧请求不会回填列表"))
			click("Specific file", "指定文件")
			wait(local("Link active file", "关联当前文件"))
			click("Link active file", "关联当前文件")
			wait("v0 · src/search.ts")
			click("Detach", "取消关联")
			click("Link file and save selection", "关联文件并保存选区")
			wait(local("This selection stays", "初始选区只在任务详情"))
			shot("selection")
			click("Create task", "创建任务")
			wait(local("Start collaboration", "开始自动协作"))
			wait(local("Acceptance criteria", "验收条件"))
			assertNoMessageQuote := func() {
				t.Helper()
				view, err := json.Marshal(getView().session.View())
				if err != nil || strings.Contains(string(view), "quote-") {
					t.Fatal("message quote action still present or view unavailable")
				}
			}
			assertNoMessageQuote()
			if h.shows("src/search.ts:1–5") {
				t.Fatal("initial code selection is still a chat message")
			}
			// Two seats occupied by one provider have the same blank-chat action.
			buttons := 0
			for _, hit := range h.driver.Snapshot().Hits {
				if !hit.IsLabel && hit.Label == local("New Demo Agent chat", "新建 示例 Agent 对话") {
					buttons++
				}
			}
			if buttons != 1 || h.shows(local("Private chat with task context", "带任务背景的私聊")) {
				t.Fatal("the home page needs one independent chat entry per provider")
			}
			shot("start")
			click("Details", "任务详情")
			click("View initial selection", "查看初始选区")
			wait("src/search.ts:1–5")
			click("Back", "返回")
			click("Back to chat", "返回讨论")
			click("Quote code", "引用选区")
			wait(local("Remove quote", "取消引用"))
			wait(local("Code excerpt", "代码摘录"))
			openMessages := func() {
				t.Helper()
				click("Assign one", "交给一人")
				click("Choose Demo Agent · Reviewer", "选择 示例 Agent · 负责审查")
				wait(local("Messages only", "仅发消息"))
			}
			previewMessages := func() string {
				t.Helper()
				click("Preview draft", "预览交办")
				waitDraft()
				value := a.prompts.queue[0].text
				h.clickShared("desktop.files.cancel")
				click("Back to editing", "返回编辑")
				return value
			}
			openMessages()
			if text := previewMessages(); strings.Count(text, "await find") != 1 || !strings.Contains(text, local("Code excerpt", "代码摘录")) || strings.Contains(text, goal) {
				t.Fatalf("explicit quote was lost, duplicated or expanded: %q", text)
			}
			click("Remove quote", "取消引用")
			fill(local("Message", "消息"), local("Check repeated queries too.", "补一个同词重搜用例。"))
			click("Add to chat", "加入讨论")
			wait(local("Check repeated queries too.", "补一个同词重搜用例。"))
			assertNoMessageQuote()
			shot("discussion")
			openMessages()
			click("Include task", "附任务背景")
			wait(local("Goal, checks and file path", "含目标、验收条件和文件路径"))
			click("Messages only", "仅发消息")
			wait(local("Messages without task context", "仅含消息，不附任务背景"))
			shot("messages-only")
			if text := previewMessages(); text != local("Check repeated queries too.", "补一个同词重搜用例。") {
				t.Fatalf("unexpected context after removing the excerpt and task: %q", text)
			}
			assign(false)
			shot("review")
			if fake.count("agents.start") != 0 {
				t.Fatal("agent started before choice")
			}
			h.sendNamed(local("Open draft", "打开草稿"))
			// An editor handoff must not depend on the conversation selected in the sidebar.
			selected := func() *agentConversation { return a.selectedAgentTab(p.docs.group) }
			h.await("editable composer", func() bool { return selected() != nil })
			c := selected()
			if !strings.Contains(c.prompt, "src/search.ts") || !strings.Contains(c.prompt, goal) || strings.Contains(c.prompt, "await find") || fake.count("agents.prompt") != 0 {
				t.Fatalf("incorrect draft or automatic submission: %q", c.prompt)
			}
			shot("native-draft")
			c.transcript.CanPrompt = true
			a.sendPrompt(p, c, surfaceButton)
			h.await("the accepted turn", func() bool { return !c.busy })
			reply := local("Added a query check. The clear-field test passes.", "已增加关键词校验，清空输入框的测试通过了。")
			confirmTurn := func(conversation *agentConversation, turn uint64, answer string) {
				t.Helper()
				seq := conversation.transcript.Revision*2 + 1
				rows := []agents.Entry{
					{Serial: seq, Turn: turn, Kind: agents.EntryUser, Text: goal},
					{Serial: seq + 1, Turn: turn, Kind: agents.EntryAssistant, Text: answer},
				}
				raw, err := json.Marshal(map[string]any{"pages": []any{map[string]any{"reset": true, "revision": seq + 1, "rows": rows}}})
				if err != nil {
					t.Fatal(err)
				}
				var projected agents.ProjectionBatch
				if err := json.Unmarshal(raw, &projected); err != nil {
					t.Fatal(err)
				}
				if !conversation.transcript.Install(projected) || !conversation.transcript.ReadyForPrompt() {
					t.Fatal("Core projection did not acknowledge the prompt")
				}
				fixtureEvent(conversation.transcript, agents.Event{Kind: "turnEnded", Turn: turn, Reason: "completed"})
				h.redraw()
			}
			confirmTurn(c, 8, reply)
			h.sendNamed(local("Share reply", "分享回复"))
			wait(local("Share this reply", "仅分享此回复"))
			shot("consent")
			h.sendNamed(local("Share this reply", "仅分享此回复"))
			wait(local("Discussion reply received", "讨论已回复"))
			if fake.count("agents.prompt") != 1 || !h.shows(reply) {
				t.Fatal("missing reviewed reply")
			}
			shot("received")
			collect("handoff")
			click("Details", "任务详情")
			wait(local("Private chat with task context", "带任务背景的私聊"))
			click("Private chat with Demo Agent · Builder", "私聊 示例 Agent · 负责实现")
			wait(local("Preview", "预览私信"))
			longNote := local(". The UI should handle late responses locally. Please compare two sequences. First, type a search and clear the field before the request returns. Second, search for the same word again immediately. The first response may arrive last, even when both requests carry identical text. Confirm that the second request alone updates the list. Use a controlled promise for each request so both completion orders can be tested without a network or a fixed sleep.",
				"，先在搜索组件内处理旧请求。请核对两个场景。第一，输入关键词，等请求发出后立即清空输入框。旧响应返回时，结果区应当保持为空。第二，再次输入完全相同的关键词，先返回后发出的请求，随后再返回最初的请求。最后显示的内容必须属于第二次搜索。两次请求的关键词相同，返回的内容却可能不同。可以在回归测试中为它们分别准备两组可区分的结果，让测试直接决定两个请求的完成顺序。请分别验证新请求先完成和旧请求先完成两种情况，避免依赖网络、计时器和本地机器速度。保留原有错误提示与加载状态，确保清空输入框后不会一直显示加载中。")
			// Type on the actual channel switch, without a second click or
			// triggering the separate Return shortcut for preview.
			h.settleChain()
			if h.shows(local("Start collaboration", "开始自动协作")) || h.driver.Snapshot().Focused != h.pageHit(local("Private", "私信")).ID {
				t.Fatal("private composer not ready after the channel change")
			}
			if err := h.driver.Type(secret + longNote + " ✓"); err != nil {
				t.Fatal(err)
			}
			click("Save locally", "存到本地")
			wait(secret)
			assertNoMessageQuote()
			click("Read more", "全文")
			wait("✓")
			click("Back", "返回")
			h.sendNamed(local("Private", "私信"))
			question := local("Can we test an empty query?", "能再测一下空关键词吗？")
			if err := h.driver.Compose("ce"); err != nil {
				t.Fatal(err)
			}
			if err := h.driver.Type(question); err != nil {
				t.Fatal(err)
			}
			if editor := h.driver.Snapshot().Editor; editor == nil || editor.Value != question || editor.Composing || len(a.prompts.queue) != 0 {
				t.Fatal("IME commit did not keep the message editable")
			}
			shot("private")
			if err := h.driver.Key(gfx.KeyEnter, 0); err != nil {
				t.Fatal(err)
			}
			waitDraft()
			if len(a.prompts.queue) != 1 || !a.prompts.queue[0].fixed || !strings.Contains(a.prompts.queue[0].text, secret) || strings.Count(a.prompts.queue[0].text, question) != 1 || strings.Contains(a.prompts.queue[0].text, reply) {
				t.Fatal("incorrect private preview")
			}
			h.sendNamed(local("Cancel", "取消"))
			click("Back to editing", "返回编辑")
			wait(local("Can we test an empty query?", "能再测一下空关键词吗？"))
			click("Team chat", "团队讨论")
			wait(local("Add to chat", "加入讨论"))
			if h.shows(secret) {
				t.Fatal("private message entered discussion")
			}
			edit := func(content string) {
				t.Helper()
				a.selectDocument(p, d.id)
				h.redraw()
				if !d.view.ApplyTextChange(editorview.PrepareTextChange(d.view.TextSnapshot(), content, 0)) {
					t.Fatal("edit failed")
				}
				h.redraw()
				h.settleChain()
			}
			v1 := "let query = \"\"\n" + strings.Replace(strings.Replace(src, "  if (!q)", "  query = q\n  if (!q)", 1), "show(rows)", "if (q === query) show(rows)", 1)
			edit(v1)
			click("Details", "任务详情")
			wait(local("Capture revision", "记录新版本"))
			click("Capture revision", "记录新版本")
			wait(local("Needs review", "待审查"))
			click("View diff", "查看差异")
			h.await("native diff", func() bool { return len(p.diffs.list) > 0 })
			if !p.diffs.list[0].readOnly() || documentText(d) != v1 {
				t.Fatal("diff altered buffer")
			}
			shot("diff")
			click("Back to chat", "返回讨论")
			assign(true)
			fake.mu.Lock()
			fake.answers["agents.start"] = "{\"session\":\"s2\"}"
			fake.answers["agents.prompt"] = "{\"turn\":9}"
			fake.mu.Unlock()
			h.sendNamed(local("Open draft", "打开草稿"))
			h.await("second role on the same provider", func() bool { return selected() != nil && selected() != c })
			reviewer := selected()
			if reviewer.handoff.thread == c.handoff.thread || !strings.Contains(reviewer.prompt, "v1") ||
				!strings.Contains(reviewer.prompt, "q === query") || !strings.Contains(reviewer.prompt, "baseline") || strings.Contains(reviewer.prompt, secret) {
				t.Fatalf("independent review: %q", reviewer.prompt)
			}
			reviewer.transcript.CanPrompt = true
			a.sendPrompt(p, reviewer, surfaceButton)
			h.await("second turn sent", func() bool { return !reviewer.busy })
			feedback := local("Line 6 still accepts the same query. Compare request IDs.", "第 6 行仍会接受同词重搜的旧结果，请比较请求序号。")
			confirmTurn(reviewer, 9, feedback)
			h.sendNamed(local("Share reply", "分享回复"))
			wait(local("Share this reply", "仅分享此回复"))
			h.sendNamed(local("Share this reply", "仅分享此回复"))
			wait(local("Feedback received", "已收到审查意见"))
			shot("reviewed")
			// Handing back to the builder must reveal the draft even if that tab was browsing history.
			c.historyOpen, c.historyPanel = true, &agentHistory{}
			assign(false)
			h.sendNamed(local("Open draft", "打开草稿"))
			h.await("review returned to original builder", func() bool {
				return selected() == c && !c.historyOpen && strings.Contains(c.prompt, feedback)
			})
			if fake.count("agents.start") != 2 || fake.count("agents.prompt") != 2 || strings.Contains(c.prompt, secret) {
				t.Fatal("leaked private text or created duplicate session")
			}
			shot("rework")
			v2 := "let requestId = 0\n" + strings.Replace(strings.Replace(src, "  if (!q)", "  const id = ++requestId\n  if (!q)", 1), "show(rows)", "if (id === requestId) show(rows)", 1)
			edit(v2)
			click("Details", "任务详情")
			click("Accept revision", "验收本版")
			h.sendNamed(local("Confirm acceptance", "确认验收"))
			h.await("recheck rejected changed buffer", func() bool { return getView().session.Err() != nil })
			h.sendNamed(local("Capture revision", "记录新版本"))
			h.await("capture succeeded", func() bool { return !getView().session.Busy() && getView().session.Err() == nil })
			wait(local("Needs review", "待审查"))
			if h.shows(local("Accept revision", "验收本版")) || !h.shows("v2") {
				t.Fatal("old review still offered")
			}
			shot("revision")
			collect("review")
			click("Back to chat", "返回讨论")
			assign(true)
			h.sendNamed(local("Open draft", "打开草稿"))
			h.await("new revision in reviewer tab", func() bool {
				return selected() == reviewer && !reviewer.historyOpen && strings.Contains(reviewer.prompt, "requestId")
			})
			fake.mu.Lock()
			fake.answers["agents.prompt"] = "{\"turn\":10}"
			fake.mu.Unlock()
			a.sendPrompt(p, reviewer, surfaceButton)
			h.await("review v2", func() bool { return !reviewer.busy })
			confirmTurn(reviewer, 10, local("v2 passes both regression checks.", "第 2 版通过两项回归检查。"))
			h.sendNamed(local("Share reply", "分享回复"))
			wait(local("Share this reply", "仅分享此回复"))
			h.sendNamed(local("Share this reply", "仅分享此回复"))
			wait(local("Feedback received", "已收到审查意见"))
			a.selectDocument(p, d.id)
			h.redraw()
			click("Details", "任务详情")
			click("Accept revision", "验收本版")
			click("Confirm acceptance", "确认验收")
			wait(local("This version was accepted", "仅此版本已验收"))
			if documentText(d) != v2 || fake.count("agents.start") != 2 {
				t.Fatal("acceptance changed the editor or relaunched a session")
			}
			shot("accepted")
			collect("accepted")
			// A second opt-in tool-window instance may agree to stop the backend
			// while the primary workbench still owns it.
			var lifetime pluginservice.ViewLifetime
			running := a.plugins.Host.Running(teamsID)
			removeProbe := a.plugins.WatchView(teamsID, "host-check", func() {})
			t.Cleanup(removeProbe)
			probe := func(event string, supported bool) {
				t.Helper()
				request, err := json.Marshal(map[string]string{"event": event, "instance": "host-check", "language": look.language})
				if err != nil {
					t.Fatal(err)
				}
				call := pluginservice.ToolWindowViewCall(getView().window, p.root, request, nil, event == "close")
				call.AgentDrafts = supported
				call.Lifetime = &lifetime
				if err := callOnWindowErr(h, "negotiate optional drafts", func(ctx context.Context) error {
					_, _, err := a.plugins.CallView(ctx, call)
					return err
				}); err != nil {
					t.Fatal(err)
				}
			}
			probe("open", false)
			if rows := collect("unavailable"); len(rows) != 1 || rows[0].Level != "WARN" || rows[0].Event != "plugins.operation.fallback_selected" || rows[0].Fields["code"] != "teams.draftsUnavailable" {
				t.Fatalf("fallback logs %v", rows)
			}
			probe("refresh", true)
			if rows := collect("restored"); len(rows) != 1 || rows[0].Level != "WARN" || rows[0].Event != "plugins.operation.recovery_finished" || rows[0].Fields["code"] != "teams.draftsUnavailable" {
				t.Fatalf("recovery logs %v", rows)
			}
			removeProbe()
			probe("close", true)
			if running == nil || a.plugins.Host.Running(teamsID) != running {
				t.Fatal("closing a sibling stopped an in-use backend")
			}
			if len(collect("closed")) != 0 {
				t.Fatal("ordinary close should be quiet")
			}
			if look.language == "en" {
				facts, err := json.Marshal(captured)
				if err != nil {
					t.Fatal(err)
				}
				if err := os.WriteFile(filepath.Join(out, "plugin-events.json"), facts, 0600); err != nil {
					t.Fatal(err)
				}
			}
			if !d.view.ApplyTextChange(editorview.PrepareTextChange(d.view.TextSnapshot(), src, 0)) {
				t.Fatal("restore fixture")
			}
			h.redraw()
			h.chromeAction(core.SetChromeOpen(teamsChrome, false))
			h.await("close view", func() bool { return getView() == nil })
			if c.handoff.view(a, p) != nil {
				t.Fatal("closed view still eligible")
			}
			h.chromeAction(core.SetChromeOpen(teamsChrome, true))
			wait(goal)
			wait("v2")
			if fake.count("agents.start") != 2 {
				t.Fatal("reopened view launched a session")
			}
			h.chromeAction(core.SetChromeOpen(teamsChrome, false))
			h.await("closed again", func() bool { return getView() == nil })
			h.settleChain()
			if a.plugins.Host.Running(teamsID) != nil {
				t.Fatal("idle view backend was not released")
			}
			h.chromeAction(core.SetChromeOpen(teamsChrome, true))
			wait(goal)
			wait("v2")
			if a.plugins.Host.Running(teamsID) == nil {
				t.Fatal("reopen did not start a new process")
			}
			exerciseTeamsPair(t, h, fake, local, wait, click, fill, shot)
			disableCtx, stop := context.WithTimeout(context.Background(), 8*time.Second)
			defer stop()
			if err := a.plugins.Disable(disableCtx, teamsID, nil); err != nil {
				t.Fatal(err)
			}
			if len(a.plugins.Host.RunningPlugins()) != 0 {
				t.Fatal("plugin still running after disable")
			}
		})
	}
}
