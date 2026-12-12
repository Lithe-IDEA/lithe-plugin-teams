"""Build an offline walkthrough exclusively from the workbench test screenshots."""
from base64 import b64encode
import json
from pathlib import Path

root = Path(__file__).resolve().parents[2] / ".artifacts"
scenes = [
    ("idle", "打开项目", "未打开协作视图时，插件没有启动后端，也没有打开协作数据库。"),
    ("create", "新建任务", "入口在右侧工具栏。填写目标和验收条件，也可以先建一个没有文件的讨论任务。"),
    ("selection", "从选区开始", "创建前核对将写入讨论的代码。插件会在本地保存整个当前文件作为基线，包括未保存的修改。"),
    ("discussion", "在讨论里交接", "选择实现成员，附上验收要求。准备交接只生成草稿，接收人和消息数量显示在输入框下方。"),
    ("review", "选择本机 Agent", "检查草稿和接收人，确认后才会打开原生会话。取消时不会发起模型请求。"),
    ("native-draft", "在会话中编辑", "左侧仍保留项目，右侧保留任务。编辑区中的原生 Agent 会话让你最后一次检查和修改提示。"),
    ("consent", "确认分享范围", "确认框列出来源、任务标题和这一条最终回复。原会话中的其他消息与工具输出不会作为附件一起回传。"),
    ("received", "带回实现结果", "确认后才把回复写进来源频道。后续交接从该成员已经确认的记录之后继续。"),
    ("private", "单独沟通", "私聊有自己的消息记录、输入和会话。切换到审查成员后，私聊内容不会出现在公共交接里。"),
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
    slides.append([heading, note, *images])

html = """<!doctype html>
<html lang="zh-CN"><meta charset="UTF-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; img-src data:">
<title>Lithe Teams · 从选区到复审</title>
<style>
*{box-sizing:border-box}body{margin:0;background:#f6f7fa;color:#192233;font:14px/1.55 -apple-system,BlinkMacSystemFont,"PingFang SC",sans-serif}
header{display:flex;align-items:center;justify-content:space-between;gap:15px;border-bottom:1px solid #dde3eb;background:white;padding:15px 3.2vw}
header b{font-size:19px;letter-spacing:-.55px}header small{margin-left:14px;color:#5d697e}
button{cursor:pointer;font:inherit;color:inherit;border:1px solid #d7dfe9;border-radius:7px;background:white;padding:.42em .86em}
button:hover{background:#e8edf6}button:focus-visible{outline:3px solid #507ae0;outline-offset:1px}button:disabled{opacity:.36;cursor:default}
main{display:grid;grid-template-columns:194px minmax(0,1fr);max-width:1550px;margin:auto;gap:30px;padding:25px 3.2vw}
nav{display:flex;flex-direction:column;gap:3px}nav button{display:flex;align-items:center;text-align:left;gap:13px;border:0;padding:8px;background:none;white-space:nowrap}
nav button span{font:12px ui-monospace,monospace;color:#73819a}nav [aria-current=true]{background:#dfe9ff;color:#174fbd;font-weight:600}
nav [aria-current=true] span{color:#174fbd}
section{min-width:0}h1{font-size:clamp(20px,2.1vw,27px);letter-spacing:-.5px;margin:0 0 6px}p{color:#4e5c73;margin:0 0 16px}
#picture{display:block;width:100%;padding:0;background:transparent;border:none;cursor:zoom-in}
img{display:block;max-width:100%;width:auto;max-height:71vh;border-radius:10px;box-shadow:0 6px 24px #14234022;margin:auto}
footer{display:flex;align-items:center;justify-content:space-between;gap:12px;margin-top:19px}
#counter{color:#526073;font-variant-numeric:tabular-nums}#next{background:#2657bf;color:white;border-color:#2657bf}
body.zoom{overflow:auto}body.zoom #picture{position:absolute;inset:0;background:#18191c;overflow:auto;z-index:1;border-radius:0;cursor:zoom-out}body.zoom img{max-width:none;max-height:none;width:max(100%,1440px);margin:auto;border-radius:0}
@media(max-width:845px){header small{display:block;margin:1px 0 0}header button{font-size:12px}main{display:flex;flex-direction:column;padding-top:14px;gap:17px}nav{flex-direction:row;overflow-x:auto}nav button{gap:6px;padding:7px}img{max-height:none}}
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
let idx=2,light=false;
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
  if(innerWidth<=845)items[idx].scrollIntoView({inline:"center",block:"nearest"});
  el("#counter").textContent=(idx+1)+" / "+slides.length+"　·　点击图片放大";
  el("#prev").disabled=idx===0;el("#next").disabled=idx===slides.length-1;
}
el("#prev").onclick=()=>show(idx-1);
el("#next").onclick=()=>show(idx+1);
el("#theme").onclick=()=>{light=!light;el("#theme").textContent=light?"切到深色中文":"切到浅色英文";show(idx)};
el("#picture").onclick=()=>document.body.classList.toggle("zoom");
document.addEventListener("keydown",e=>{
  if(e.key==="Escape")document.body.classList.remove("zoom");
  if(e.key==="ArrowLeft")show(idx-1);
  if(e.key==="ArrowRight")show(idx+1);
});
show(idx);
</script>
</html>"""
(root / "walkthrough.html").write_text(html.replace("__DATA__", json.dumps(slides, ensure_ascii=False)), encoding="utf-8")
