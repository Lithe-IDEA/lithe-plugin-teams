//go:build vivahead && lithevisual

package workbench

import (
	"encoding/json"
	"os"
	"strings"
	"testing"
	"time"

	"github.com/1lck/Lithe-IDEA/desktop/internal/agents"
	"github.com/1lck/Lithe-IDEA/desktop/internal/core"
	"github.com/1lck/Lithe-IDEA/desktop/internal/i18n"
)

// This runs after a manual exchange in the same panel. Only the model event
// source is synthetic. The host, plugin process, view events, file checks,
// state store and routing are real. No network or account is needed in CI.
func exerciseTeamsPair(t *testing.T, h *harness, fake *agentCore, local func(string, string) string, wait func(string), click func(string, string), fill func(string, string), shot func(string)) {
	t.Helper()
	a := h.app
	source := "export const revision = 0\n"
	d := openAgentContextFile(t, h, "src/pair.js", source)
	h.redraw()
	click("Tasks", "全部任务")
	wait(local("Create task", "创建任务"))
	fill(local("Goal", "目标"), local("Fix stale results", "修复重复请求"))
	fill(local("Check", "验收"), local("Show only the latest response.", "只展示最后一次回复。"))
	click("Use active file", "记录当前文件")
	wait("src/pair.js")
	first := a.agentsView.catalog[0]
	first.DisplayName = "Maple"
	second := first
	second.AgentID, second.DisplayName = "second", "Cedar"
	a.agentsView.catalog = []agents.CatalogAgent{first, second}
	a.agentsView.catalogRevision++
	click("Create task", "创建任务")
	wait(local("Start collaboration", "开始自动协作"))
	wait("Cedar")
	shot("pair")
	click("Private chat with Maple", "私聊 Maple")
	// Do not press Return before switching away. Actual users can change
	// channels while still editing and the input must keep its destination.
	h.sendNamed(local("Message", "消息"))
	if err := h.driver.Type("private note"); err != nil {
		t.Fatal(err)
	}
	click("Private chat with Cedar", "私聊 Cedar")
	if h.shows("private note") {
		t.Fatal("an unsubmitted note crossed channels")
	}
	click("Private chat with Maple", "私聊 Maple")
	wait("private note")
	shot("direct")
	click("Swap agents", "交换两位 Agent 的职责")
	wait("private note")
	click("Private chat with Cedar", "私聊 Cedar")
	if h.shows("private note") {
		t.Fatal("swapping reassigned a private draft")
	}
	click("Private chat with Maple", "私聊 Maple")
	wait("private note")
	shot("swapped")
	starts, prompts := fake.count("agents.start"), fake.count("agents.prompt")
	existing := len(a.agentsView.conversations)
	configure := func(session, turn string) {
		fake.mu.Lock()
		defer fake.mu.Unlock()
		fake.answers["agents.start"] = "{\"session\":\"" + session + "\"}"
		fake.answers["agents.prompt"] = "{\"turn\":" + turn + "}"
	}
	configure("pair-first", "1")
	click("Start collaboration", "开始自动协作")
	label := i18n.Shared(a.language(), "desktop.agents.relay.start")
	wait(label)
	shot("auto-grant")
	if len(a.prompts.queue) != 1 || !a.prompts.queue[0].pair || !a.prompts.queue[0].fixed ||
		!strings.HasPrefix(a.prompts.queue[0].destinations[0], "Cedar") || !strings.HasPrefix(a.prompts.queue[0].destinations[1], "Maple") ||
		strings.Contains(a.prompts.queue[0].text, "private note") || fake.count("agents.start") != starts {
		t.Fatal("a proposal is not consent")
	}
	h.sendNamed(label)
	answers := []string{"Draft one", "REVISE v1\nCheck repeated requests.", "Draft two", "PASS v2\nVerified repeated requests."}
	var sessions [2]*agentConversation
	versions := []string{source, "export const revision = 1\n", "export const revision = 2\n"}
	// From here through completion the driver never clicks, types or submits input.
	for i, answer := range answers {
		idx, ver := i%2, (i+1)/2
		next := i + 1
		if i < 2 {
			h.await("new dedicated session", func() bool {
				r := a.agentsView.activeRelay
				return r != nil && r.step.Step == next && r.sessions[idx] != nil
			})
			c := a.agentsView.activeRelay.sessions[idx]
			sessions[idx] = c
			a.post(func(*App) { c.transcript.CanPrompt = true })
		}
		h.awaitWithin(12*time.Second, "automatic prompt", func() bool {
			r := a.agentsView.activeRelay
			return r != nil && r.step.Step == next && r.phase == relayAnswer && r.turn != 0
		})
		r := a.agentsView.activeRelay
		c := r.sessions[idx]
		if c.agent.Key() != [2]string{second.Key(), first.Key()}[idx] {
			t.Fatal("the run ignored the displayed assignment")
		}
		if i == 2 {
			shot("auto-revise")
		}
		if c != sessions[idx] || r.turn != uint64(i/2+1) || len(a.prompts.queue) != 0 || len(a.agentsView.conversations) != existing+min(2, next) {
			t.Fatal("unexpected session, turn or second consent")
		}
		sent := fake.sent("agents.prompt")
		if len(sent) != prompts+next {
			t.Fatalf("unexpected prompt count: %d", len(sent))
		}
		var cmd struct{ Session, Text string }
		if err := json.Unmarshal(sent[len(sent)-1], &cmd); err != nil {
			t.Fatal(err)
		}
		if cmd.Session != c.transcript.Session || cmd.Text != r.step.Text {
			t.Fatal("wrong provider or payload")
		}
		var body struct {
			Current, File string
			Discussion    []struct{ Text string }
		}
		rows := strings.Split(cmd.Text, "\n")
		if err := json.Unmarshal([]byte(rows[len(rows)-1]), &body); err != nil {
			t.Fatal(err)
		}
		if body.File != "src/pair.js" || body.Current != versions[ver] || strings.Contains(cmd.Text, "src/search.ts") || strings.Contains(cmd.Text, "private note") {
			t.Fatal("cross-task leak or stale snapshot")
		}
		if i > 0 && (len(body.Discussion) != 1 || body.Discussion[0].Text != answers[i-1]) {
			t.Fatal("missing or repeated feedback")
		}
		if idx == 0 {
			if err := os.WriteFile(d.path, []byte(versions[ver+1]), 0600); err != nil {
				t.Fatal(err)
			}
		}
		if i == 0 {
			configure("pair-second", "1")
		} else {
			configure("must-not-relaunch", "2")
		}
		turn := r.turn
		a.post(func(a *App) {
			serial := uint64(10 * next)
			entries := []agents.Entry{{Kind: agents.EntryUser, Serial: serial, Turn: turn, Text: cmd.Text}, {Kind: agents.EntryTool, Serial: serial + 1, Turn: turn, Output: "private test trace"}, {Kind: agents.EntryAssistant, Serial: serial + 2, Turn: turn, Text: answer}}
			raw, err := json.Marshal(map[string]any{"pages": []any{map[string]any{"reset": true, "revision": serial + 2, "rows": entries, "header": map[string]any{"canPrompt": true}}}})
			if err != nil {
				t.Fatal(err)
			}
			var update agents.ProjectionBatch
			if err = json.Unmarshal(raw, &update); err != nil {
				t.Fatal(err)
			}
			applyAgentBatch(&a.agentsView, agents.EventBatch{Next: serial + 3, Events: []agents.SessionEvent{{Sequence: serial + 3, Session: cmd.Session, Event: agents.Event{Kind: "turnEnded", Turn: turn, Reason: "completed"}}}, Projections: map[string]agents.ProjectionBatch{cmd.Session: update}}, a.now())
		})
	}
	wait(local("Awaiting acceptance", "待你验收"))
	h.await("dedicated sessions released", func() bool { return a.agentsView.activeRelay == nil })
	if existing != len(a.agentsView.conversations) || fake.count("agents.start") != starts+2 || fake.count("agents.prompt") != prompts+4 || sessions[0] == sessions[1] || !h.shows("PASS v2") || documentText(d) != versions[2] || h.shows(local("This version was accepted", "仅此版本已验收")) {
		t.Fatal("did not stop at the reviewed, unaccepted revision")
	}
	shot("auto-ready")
	click("Back to chat", "返回讨论")
	wait(local("Review changes", "查看改动并验收"))
	if h.shows("private note") {
		t.Fatal("completed run reopened a private chat")
	}
	click("Review changes", "查看改动并验收")
	wait(local("Accept revision", "验收本版"))
	h.chromeAction(core.SetChromeOpen(teamsChrome, false))
	h.settleChain()
	h.chromeAction(core.SetChromeOpen(teamsChrome, true))
	wait(local("Awaiting acceptance", "待你验收"))
	if !h.shows("PASS v2") || a.agentsView.activeRelay != nil || fake.count("agents.start") != starts+2 {
		t.Fatal("reopening must restore evidence, not authority")
	}
}
