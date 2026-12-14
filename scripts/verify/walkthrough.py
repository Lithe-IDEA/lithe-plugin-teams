"""Build an offline walkthrough exclusively from the workbench test screenshots."""
from base64 import b64encode
import json
from pathlib import Path

root = Path(__file__).resolve().parents[2] / ".artifacts"
scenes = [
    ("free-start", "自由协作", "只填目标就能开始。选「指定文件」后，才能关联文件并按版本审查。"),
    ("free-grant", "核对范围", "直接输入需求并开始协作。确认授权时，当前输入加入团队讨论。取消授权不会发送消息。"),
    ("free-result", "验收结果", "实现和审查在两个独立会话中进行。核对结果后由你决定是否验收，无需打开文件。"),
    ("pair", "选择协作成员", "任务顶部列出负责实现和审查的 Agent。中间按钮可以交换职责。点「开始自动协作」先看授权范围。"),
    ("new-tab", "新建独立对话", "点「新建 Maple 对话」直接在编辑器打开空白标签页。任务内容不会自动带入，发送由你决定。"),
    ("second-tab", "并排保留多个会话", "再点「新建 Cedar 对话」，Maple 标签和其中未发送的文字会保留。再次选择同一成员也可以另开对话。"),
    ("direct", "带任务背景的私聊", "需要带上目标和验收条件时，从「任务详情」里选择成员。回车可预览，点「打开草稿」后在会话中发送。"),
    ("swapped", "交换职责", "Maple 换到审查席后，刚才的私信草稿仍属于 Maple。私信不会进入自动协作。"),
    ("unsaved", "核对未保存的修改", "另一个示例中，关联文件有未保存的编辑。Teams 显示文件名并保留输入。确认要保留改动后先保存，再点「重新检查文件」。"),
    ("new-revision", "确认要记录的版本", "已保存内容和任务记录不同时，点「记录新版本并预览」。旧版审查随之失效。取消授权会保留已确认的版本，不会启动会话。"),
    ("auto-grant", "只授权本次", "核对两位成员、关联文件、首轮提示和费用范围。点「仅授权本次协作」允许最多三轮或十五分钟的交接。取消不会启动会话。"),
    ("auto-revise", "按意见返工", "审查方要求修正重复请求。工作台自动把反馈带回原实现会话，不用手工复制。工具权限仍由各自会话处理。"),
    ("auto-ready", "等你验收", "第 2 版复审通过，自动协作已经停止。用「查看差异」检查代码。是否验收由你决定。以下步骤另用一个任务演示手动流程。"),
    ("idle", "打开项目", "未打开协作视图时，插件没有启动后端，也没有打开协作数据库。"),
    ("create", "新建任务", "自由协作只需填写目标。这里演示按文件版本审查，先选「指定文件」，再主动关联文件并填写验收条件。"),
    ("selection", "从选区开始", "初始选区仅在任务详情中查看，不会作为讨论消息交给成员。插件在本地保存当前文件作为基线，包括未保存的修改。"),
    ("start", "查看任务", "一个提供者也能承担两项职责。两个席位会打开各自的原生会话，私聊和消息进度相互独立。"),
    ("discussion", "在讨论里交接", "输入框下方的「引用选区」可以附上代码。点「加入讨论」保存公开消息。要单独交给某位成员，点「交给一人」选择接收人，然后预览。"),
    ("empty-add", "空消息不会重复提交", "一条消息已经加入讨论后，输入框会清空。再次点击只会提示输入新消息或主动引用选区。要把已有消息交给某位成员，点「交给一人」。"),
    ("messages-only", "选择交办内容", "默认只带消息。点「附任务背景」可加入目标和验收条件。只有指定文件后才会附加路径，公开交给审查成员时还会附带两版有差异的文件全文。"),
    ("review", "核对收件人", "检查草稿和接收人，确认后才会打开原生会话。取消时不会发起模型请求。"),
    ("native-draft", "在会话中编辑", "左侧仍保留项目，右侧保留任务。编辑区中的原生 Agent 会话让你最后一次检查和修改提示。"),
    ("consent", "确认分享范围", "确认框列出来源、任务标题和这一条最终回复。原会话中的其他消息与工具输出不会作为附件一起回传。"),
    ("received", "带回实现结果", "确认后才把回复写进来源频道。后续交接从该成员已经确认的记录之后继续。"),
    ("private", "单独沟通", "在「任务详情」选择成员后，点「存到本地」只保留一条私聊记录。回车或点「预览私信」可先检查内容，另一位成员看不到这条私信。"),
    ("diff", "检查第 1 版", "只读对比显示基线和当前文件。第 1 版校验了关键词，但同词重搜仍可能遇到乱序响应。"),
    ("reviewed", "审查者指出竞态", "同一提供者的第二条独立会话只收到获准共享的消息和这一版快照。反馈指出了第 6 行的问题。"),
    ("rework", "回到原实现会话", "切回实现成员，草稿带上审查意见并回到原会话。测试核对了启动次数，未新建第三条会话。"),
    ("revision", "第 2 版重新审查", "改成比较请求序号后重新记录。原有审查已过期，验收入口暂时不可用。"),
    ("accepted", "用户确认验收", "第 2 版收到复审意见后，用户核对当前文件再验收。提交、推送和合并仍需另行操作。"),
]
slides = []
for name, heading, note in scenes:
    images = []
    for variant in ("dark-zh-Hans", "light-en"):
        data = (root / "screens" / f"{name}-{variant}.png").read_bytes()
        if not data.startswith(b"\x89PNG\r\n\x1a\n"):
            raise ValueError(name)
        images.append("data:image/png;base64," + b64encode(data).decode("ascii"))
    slides.append([heading, note, *images, name])

html = """<!doctype html>
<html lang="zh-CN"><meta charset="UTF-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; img-src data:">
<title>Lithe Teams · 双会话协作与手动交办</title>
<style>
*{box-sizing:border-box}body{margin:0;background:#f6f7fa;color:#192233;font:14px/1.55 -apple-system,BlinkMacSystemFont,"PingFang SC",sans-serif}
header{display:flex;align-items:center;justify-content:space-between;gap:15px;border-bottom:1px solid #dde3eb;background:white;padding:15px 3.2vw}
header b{font-size:19px;letter-spacing:-.55px}header small{margin-left:14px;color:#5d697e}
button{cursor:pointer;font:inherit;color:inherit;border:1px solid #d7dfe9;border-radius:7px;background:white;padding:.42em .86em}
button:hover{background:#e8edf6}button:focus-visible{outline:3px solid #507ae0;outline-offset:1px}button:disabled{opacity:.36;cursor:default}
main{display:grid;grid-template-columns:194px minmax(0,1fr);max-width:1550px;margin:auto;gap:30px;padding:25px 3.2vw}
nav{display:flex;flex-direction:column;gap:3px;max-height:calc(100vh - 125px);overflow:auto;align-self:start}nav button{display:flex;flex:none;align-items:center;text-align:left;gap:13px;border:0;padding:8px;background:none;white-space:nowrap}
nav button span{font:12px ui-monospace,monospace;color:#73819a}nav [aria-current=true]{background:#dfe9ff;color:#174fbd;font-weight:600}
nav [aria-current=true] span{color:#174fbd}
section{min-width:0}h1{font-size:clamp(20px,2.1vw,27px);letter-spacing:-.5px;margin:0 0 6px}p{color:#4e5c73;margin:0 0 16px}
#picture{display:block;width:100%;padding:0;background:transparent;border:none;cursor:zoom-in}
img{display:block;max-width:100%;width:auto;max-height:clamp(220px,100vh - 270px,71vh);border-radius:10px;box-shadow:0 6px 24px #14234022;margin:auto}
footer{display:flex;align-items:center;justify-content:space-between;gap:12px;margin-top:19px}
#counter{color:#526073;font-variant-numeric:tabular-nums}#next{background:#2657bf;color:white;border-color:#2657bf}
body.zoom{overflow:auto}body.zoom #picture{position:fixed;inset:0;background:#18191c;overflow:auto;z-index:1;border-radius:0;cursor:zoom-out}body.zoom img{max-width:none;max-height:none;width:max(100%,1440px);margin:auto;border-radius:0}
@media(max-width:845px){header small{display:block;margin:1px 0 0}header button{font-size:12px;white-space:nowrap}footer{gap:4px;flex-wrap:wrap}footer button{font-size:12px}#counter{font-size:12px}main{display:flex;flex-direction:column;padding-top:14px;gap:17px}nav{align-self:stretch;flex-direction:row;overflow-x:auto;max-height:none}nav button{gap:6px;padding:7px}img{max-height:none}}
</style>
<header><div><b>Lithe Teams</b><small>macOS 无头工作台截图 · Agent 回复来自测试替身</small></div><button id="theme">切到浅色英文</button></header>
<main>
<nav aria-label="流程步骤"></nav>
<section>
<div aria-live="polite"><h1></h1><p></p></div>
<button id="picture" aria-label="放大或还原截图"><img alt=""></button>
<footer><button id="prev">← 上一步</button><span id="counter"></span><button id="next">下一步 →</button></footer>
</section>
</main>
<script>
const slides=__DATA__;
const el=s=>document.querySelector(s);
let idx=0,light=false;
const items=slides.map(([name],i)=>{
  const b=document.createElement("button"), num=document.createElement("span");
  num.textContent=(i+1).toString().padStart(2,"0");
  b.append(num,name); b.onclick=()=>show(i); el("nav").append(b); return b;
});
function show(i){
  idx=Math.min(slides.length-1,Math.max(0,i));
  const row=slides[idx];
  el("h1").textContent=row[0]; el("p").textContent=row[1];
  el("img").alt=row[0];el("img").src=row[light?3:2];
  items.forEach((b,j)=>b.setAttribute("aria-current",j===idx?"true":"false"));
  items[idx].scrollIntoView({inline:"center",block:"nearest"});
  el("#counter").textContent=(idx+1)+" / "+slides.length+"　·　点击图片放大";
  el("#prev").disabled=idx===0;el("#next").disabled=idx===slides.length-1;
}
el("#prev").onclick=()=>show(idx-1);
el("#next").onclick=()=>show(idx+1);
el("#theme").onclick=()=>{light=!light;el("#theme").textContent=light?"切到深色中文":"切到浅色英文";show(idx)};
el("#picture").onclick=()=>{
  if(document.body.classList.toggle("zoom")){
    const image=el("#picture");
    image.scrollLeft=["auto-grant","review","consent","diff"].includes(slides[idx][4])?(image.scrollWidth-image.clientWidth)/2:image.scrollWidth;
    image.scrollTop=0;
  }
};
document.addEventListener("keydown",e=>{
  if(e.key==="Escape")document.body.classList.remove("zoom");
  if(e.key==="ArrowLeft")show(idx-1);
  if(e.key==="ArrowRight")show(idx+1);
});
show(idx);
</script>
</html>"""
(root / "walkthrough.html").write_text(html.replace("__DATA__", json.dumps(slides, ensure_ascii=False)), encoding="utf-8")
