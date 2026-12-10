"""Visual system (SPEC-0019 4.5): black, hairlines, one accent; plus the inline JS (< 12 KB)."""

CSS = """
:root{--bg:#000000;--surface:#0a0a0b;--hairline:rgba(237,237,238,0.12);--hairline-strong:rgba(237,237,238,0.24);
--text-primary:#ffffff;--text-body:#ededee;--text-muted:rgba(237,237,238,0.62);--text-tertiary:rgba(237,237,238,0.40);
--accent:#78aaff;--accent-glow:0 0 5px rgba(120,170,255,0.38);--warn:#e3b25a;--fail:#ff6b6b;
--font-display:"Inter Tight",Inter,"Helvetica Neue",Arial,sans-serif;
--font-ui:Inter,system-ui,-apple-system,"Segoe UI",Arial,sans-serif;
--font-mono:ui-monospace,"SFMono-Regular",Consolas,"Liberation Mono",monospace;
--radius:2px;--radius-media:4px;--container:1180px;--gutter:clamp(24px,4.5vw,72px);
--s1:4px;--s2:8px;--s3:12px;--s4:16px;--s5:20px;--s6:24px;--s8:32px;--s10:40px;--s12:48px;--s16:64px;color-scheme:dark}
*{box-sizing:border-box}
[hidden]{display:none!important}
html{background:var(--bg);scroll-behavior:smooth;scroll-padding-top:64px}
body{margin:0;background:var(--bg);color:var(--text-body);font:400 14px/1.55 var(--font-ui);-webkit-font-smoothing:antialiased;font-variant-numeric:tabular-nums}
a{color:inherit;text-decoration:none;border-bottom:1px solid var(--hairline-strong);transition:border-color .2s,color .2s}
a:hover{border-color:var(--text-muted);color:var(--text-primary)}
:focus-visible{outline:1px solid var(--accent);outline-offset:2px}
code,.mono{font-family:var(--font-mono);font-size:12px;font-variant-numeric:tabular-nums}
.nw{white-space:nowrap}
p{margin:0}
.wrap{max-width:calc(var(--container) + 2 * var(--gutter));padding:0 var(--gutter);margin:0 auto}
.sr{position:absolute;width:1px;height:1px;overflow:hidden;clip:rect(0 0 0 0);white-space:nowrap}
.muted{color:var(--text-muted)}.ter{color:var(--text-tertiary)}.sm{font-size:12px}.hi{color:var(--text-primary)}
.top{position:sticky;top:0;z-index:5;background:rgba(0,0,0,.88);border-bottom:1px solid var(--hairline);-webkit-backdrop-filter:blur(10px);backdrop-filter:blur(10px)}
.top .wrap{display:flex;align-items:center;gap:var(--s8);height:52px}
.tfresh{margin-left:auto;display:inline-flex;align-items:center;gap:8px;font-size:12px;color:var(--text-muted);white-space:nowrap}
.wordmark{font:500 13px/1 var(--font-ui);letter-spacing:.42em;color:var(--text-primary);border:0;white-space:nowrap}
.nav{display:flex;gap:var(--s4);overflow-x:auto;scrollbar-width:none;font-size:12px}
.nav a{border:0;color:var(--text-tertiary);white-space:nowrap;padding:4px 0}
.nav a:hover{color:var(--text-body)}
.hero{padding:var(--s12) 0 var(--s10)}
.hero h1{font:300 clamp(36px,3.2vw,48px)/1.1 var(--font-display);letter-spacing:-.035em;color:var(--text-primary);margin:var(--s6) 0 0;max-width:22em}
.lead{color:var(--text-primary)}.dim{color:var(--text-muted)}
.meta{display:flex;flex-wrap:wrap;align-items:center;gap:var(--s2) var(--s6);margin-top:var(--s8);font-size:13px;color:var(--text-muted)}
.meta code{color:var(--text-body)}
.live{display:inline-flex;align-items:center;gap:10px;color:var(--text-body)}
.dot{display:inline-block;width:6px;height:6px;border-radius:50%;background:var(--accent);box-shadow:var(--accent-glow);flex:none}
.dot.warn{background:var(--warn);box-shadow:none}.dot.fail{background:var(--fail);box-shadow:none}
.eyebrow{font:500 12px/1 var(--font-ui);letter-spacing:.08em;text-transform:uppercase;color:var(--text-muted);margin:0 0 var(--s3)}
.eyebrow span{color:var(--text-tertiary)}
.sec{border-top:1px solid var(--hairline);padding:var(--s8) 0 var(--s10)}
.sec-h{display:flex;justify-content:space-between;align-items:flex-end;gap:var(--s6);margin-bottom:var(--s5)}
.sec h2{font:300 30px/1.18 var(--font-display);letter-spacing:-.02em;margin:0;max-width:40em;color:var(--text-primary)}
.fold{background:none;border:1px solid transparent;border-radius:var(--radius);color:var(--text-tertiary);font:500 12px/1 var(--font-ui);padding:7px 10px;cursor:pointer;flex:none}
.fold:hover{color:var(--text-body);border-color:var(--hairline)}
.stats{display:grid;grid-template-columns:repeat(2,minmax(0,1fr));column-gap:var(--s8)}
.stat{border-top:1px solid var(--hairline);padding:var(--s4) 0 var(--s5)}
.k{font:500 12px/1.2 var(--font-ui);letter-spacing:.08em;text-transform:uppercase;color:var(--text-muted)}
.fig{font:300 48px/1 var(--font-display);letter-spacing:-.035em;color:var(--text-primary);margin:var(--s3) 0 var(--s2);white-space:nowrap}
.fig small{font-size:20px;letter-spacing:-.01em;color:var(--text-muted);margin-left:6px}
.fig small.u{margin-left:1px}
.cap{font-size:14px;color:var(--text-muted);line-height:1.45}
.cap.sm{font-size:12px}
.grid2,.grid3,.split{display:grid;gap:var(--s4);grid-template-columns:repeat(2,minmax(0,1fr))}
.split{grid-template-columns:minmax(0,1.65fr) minmax(0,1fr);align-items:start}
.full{grid-column:1/-1}
.panel{background:var(--surface);border:1px solid var(--hairline);border-radius:var(--radius);padding:var(--s5) var(--s6);min-width:0}
.ph{display:flex;justify-content:space-between;align-items:baseline;gap:var(--s4);margin-bottom:var(--s4)}
.ph h3{font:500 12px/1.2 var(--font-ui);letter-spacing:.08em;text-transform:uppercase;color:var(--text-muted);margin:0}
.ph span{font-size:12px;color:var(--text-tertiary)}
.gap{margin-top:var(--s4)}
.ms{display:grid;grid-template-columns:repeat(2,minmax(0,1fr));column-gap:var(--s5)}
.ms div{border-top:1px solid var(--hairline);padding:var(--s3) 0 var(--s4)}
.ms b{display:block;font:300 34px/1.05 var(--font-display);letter-spacing:-.03em;color:var(--text-primary);margin:var(--s2) 0 var(--s1)}
.ms b small{font-size:15px;color:var(--text-muted);margin-left:3px}
.t{width:100%;border-collapse:collapse;font-size:13px}
.t th{font:500 11px/1.2 var(--font-ui);letter-spacing:.08em;text-transform:uppercase;color:var(--text-muted);text-align:left;padding:0 var(--s3) var(--s3) 0;border-bottom:1px solid var(--hairline-strong);white-space:nowrap;vertical-align:bottom}
.t td{padding:8px var(--s3) 8px 0;border-bottom:1px solid var(--hairline);vertical-align:middle}
.t tbody tr{transition:background .2s}
.t tbody tr:hover{background:rgba(237,237,238,.03)}
.t .r{text-align:right}
.t tfoot td{color:var(--text-primary);border-bottom:0;border-top:1px solid var(--hairline-strong)}
.t th.c{text-transform:none;letter-spacing:0;font:500 11px/1.2 var(--font-mono)}
.t th button{all:unset;cursor:pointer;display:inline-flex;gap:4px;align-items:center}
.t th button:focus-visible{outline:1px solid var(--accent);outline-offset:3px}
.t th[aria-sort] button::after{content:"\\2195";color:var(--text-tertiary);font-size:10px}
.t th[aria-sort=ascending] button::after{content:"\\2191";color:var(--accent)}
.t th[aria-sort=descending] button::after{content:"\\2193";color:var(--accent)}
.t.mini{font-size:12px;margin-top:var(--s3)}.t.mini td,.t.mini th{padding:6px var(--s3) 6px 0}
.sub{font-size:12px;color:var(--text-muted);margin-top:3px;max-width:230px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.pill{display:inline-flex;align-items:center;gap:3px;font:500 11px/1 var(--font-mono);padding:4px 6px;border:1px solid var(--hairline);border-radius:var(--radius);color:var(--text-body);white-space:nowrap}
.pill.ok{color:var(--accent);border-color:rgba(120,170,255,.35)}
.pill.pend{color:var(--text-tertiary);border-style:dashed}
.pill.flag{color:var(--text-muted);font-family:var(--font-ui);letter-spacing:.04em}
.rounds{display:flex;align-items:center;gap:4px;flex-wrap:wrap}.rounds i{font-style:normal;color:var(--text-tertiary);font-size:11px}
.st{display:inline-flex;align-items:center;gap:8px;white-space:nowrap;color:var(--text-body)}
.st::before{content:"";width:7px;height:7px;border-radius:50%;border:1px solid currentColor;flex:none;box-sizing:border-box}
.st-merged::before{background:var(--accent);border-color:var(--accent);box-shadow:var(--accent-glow)}
.st-in_review::before{background:#fff;border-color:#fff}
.st-in_progress::before{border-color:#fff;background:transparent}
.st-correction::before{background:var(--warn);border-color:var(--warn)}
.st-blocked::before{background:var(--fail);border-color:var(--fail)}
.st-planned,.st-drafting{color:var(--text-tertiary)}
.st-drafting::before{border-style:dashed}
.track{display:grid;grid-template-columns:repeat(var(--waves,7),minmax(150px,1fr));overflow-x:auto;padding-bottom:var(--s2)}
.wave{padding-right:var(--s3);min-width:0}
.node-row{position:relative;height:13px;display:flex;align-items:center}
.node-row::after{content:"";position:absolute;left:0;right:0;top:6px;height:1px;background:var(--hairline-strong)}
.wave:last-child .node-row::after{right:auto;width:24px}
.wave.done .node-row::after{background:rgba(120,170,255,.5)}
.node{position:relative;z-index:1;width:11px;height:11px;border-radius:50%;border:1px solid var(--text-tertiary);background:var(--bg)}
.wave.done .node{background:var(--accent);border-color:var(--accent);box-shadow:var(--accent-glow)}
.wave.in_progress .node{border-color:#fff}
.wave.in_progress .node::after{content:"";position:absolute;inset:2px;border-radius:50%;background:#fff}
.wave .k{margin-top:var(--s4)}
.wn{font:300 17px/1.25 var(--font-display);letter-spacing:-.01em;color:var(--text-primary);margin:var(--s2) 0 var(--s1);min-height:64px}
.wm{font-size:12px;color:var(--text-tertiary);margin-bottom:var(--s3);white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.chips{list-style:none;margin:0;padding:0;display:grid;gap:6px}
.chip{border:1px solid var(--hairline);border-radius:var(--radius);padding:9px 10px;background:var(--surface);transition:background .2s}
.chip:hover{background:#111113}
.chip .id{font:500 12px/1 var(--font-mono);color:var(--text-primary)}
.chip .tt{font-size:12px;line-height:1.35;color:var(--text-muted);margin:5px 0 8px;display:-webkit-box;-webkit-line-clamp:2;-webkit-box-orient:vertical;overflow:hidden}
.chip .st{font-size:11px}
.chip .cpr{display:flex;gap:6px;align-items:center;margin-top:6px;font-size:11px}.chip .cpr a{font-size:11px}
.chip.c-planned,.chip.c-drafting{background:transparent;border-style:dashed}
.chip.c-planned .id,.chip.c-drafting .id{color:var(--text-muted)}
.oob{display:flex;align-items:center;gap:var(--s4);margin-top:var(--s6);padding-top:var(--s4);border-top:1px solid var(--hairline)}
.oob .chip{min-width:220px}
.tools{display:flex;gap:var(--s2);align-items:center;flex-wrap:wrap;margin-bottom:var(--s4)}
.needs-js{display:none}.js .needs-js{display:flex}
.inp{background:var(--bg);border:1px solid var(--hairline-strong);border-radius:var(--radius);color:var(--text-body);font:13px var(--font-ui);padding:7px 10px;width:220px}
.inp::placeholder{color:var(--text-tertiary)}
.inp:focus{outline:none;border-color:var(--accent);box-shadow:var(--accent-glow)}
.btn{background:transparent;border:1px solid var(--hairline);border-radius:var(--radius);color:var(--text-muted);font:500 12px/1 var(--font-ui);padding:7px 10px;cursor:pointer;transition:background .2s,color .2s}
.btn:hover{background:rgba(237,237,238,.05);color:var(--text-body)}
.btn[aria-pressed=true]{color:var(--text-primary);border-color:rgba(237,237,238,.45);background:rgba(237,237,238,.07)}
.count{margin-left:auto;font-size:12px;color:var(--text-tertiary)}
.hb{position:relative;height:6px;background:rgba(237,237,238,.07);border-radius:1px;min-width:120px}
.hb i{position:absolute;left:0;top:0;bottom:0;background:var(--accent);opacity:.8;border-radius:1px}
.hb b{position:absolute;top:-3px;width:1px;height:12px;background:#fff}
.hb.near i,.hb.over i{background:rgba(237,237,238,.55);opacity:1}.hb.near b{background:var(--warn);width:2px}.hb.over b{background:var(--fail);width:2px}
.hb.plain i{background:rgba(237,237,238,.55);opacity:1}
.near-t{color:var(--warn)}.over-t{color:var(--fail)}
.stack{display:flex;height:8px;min-width:160px;background:rgba(237,237,238,.04)}
.stack i{display:block;height:100%;border-right:1px solid var(--bg)}
.l-Rust{background:var(--accent)}.l-TypeScript{background:rgba(255,255,255,.88)}.l-Python{background:rgba(237,237,238,.58)}
.l-TOML{background:rgba(237,237,238,.36)}.l-Markdown{background:rgba(237,237,238,.22)}.l-CSS{background:rgba(237,237,238,.12)}
.legend{display:flex;flex-wrap:wrap;gap:var(--s2) var(--s5);font-size:12px;color:var(--text-muted);margin-bottom:var(--s4)}
.legend span{display:inline-flex;align-items:center;gap:6px}
.sw{display:inline-block;width:10px;height:10px;border-radius:1px}
.rows{list-style:none;margin:0;padding:0}
.rows li{display:grid;grid-template-columns:minmax(0,1fr) auto;gap:6px var(--s4);align-items:center;padding:9px 0;border-bottom:1px solid var(--hairline);font-size:13px}
.rows li:last-child{border-bottom:0}
.rows .hb{grid-column:1/-1;min-width:0}
.rows .v{color:var(--text-primary);font-variant-numeric:tabular-nums}
.commits{list-style:none;margin:0;padding:0}
.commits li{display:grid;grid-template-columns:64px 150px minmax(0,1fr) 132px;gap:var(--s4);align-items:baseline;padding:9px 0;border-bottom:1px solid var(--hairline);font-size:13px}
.commits .ty{font:500 12px var(--font-mono);color:var(--text-muted);white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.commits .su{white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.commits time{font:12px var(--font-mono);color:var(--text-tertiary);text-align:right}
.chart{display:block;width:100%;height:auto}
.chart .grid{stroke:rgba(237,237,238,.08);stroke-width:1;stroke-dasharray:2 4}
.chart .base{stroke:rgba(237,237,238,.22);stroke-width:1}
.chart .ax{fill:rgba(237,237,238,.48);font:11px var(--font-ui)}
.chart .ax.mono{font:500 11px var(--font-mono);fill:rgba(237,237,238,.7)}
.chart .ax.val{fill:var(--text-body)}
.chart .ax.sm{font-size:10px}
.chart .ok-t{fill:var(--accent)}
.chart .bar-a{fill:var(--accent)}
.chart .tick{fill:rgba(237,237,238,.16)}
.chart .ok-dot{fill:var(--accent)}
.chart .pend{fill:none;stroke:rgba(237,237,238,.45);stroke-dasharray:2 2}
.chart .unrec{fill:none;stroke:rgba(237,237,238,.45);stroke-dasharray:3 3}
.glow{filter:drop-shadow(0 0 3px rgba(120,170,255,.6))}
.spark{display:block}
details.data{margin-top:var(--s3);font-size:12px;color:var(--text-tertiary)}
details.data summary{cursor:pointer;width:max-content}
details.data summary:hover{color:var(--text-body)}
.runs{display:flex;flex-wrap:wrap;gap:3px;margin:var(--s3) 0}
.run{display:block;width:13px;height:13px;border:0;border-radius:1px;background:rgba(237,237,238,.2)}
.run:hover{opacity:.7}
.run.success{background:var(--accent)}.run.failure,.run.timed_out,.run.startup_failure{background:var(--fail)}
.run.in_progress{background:transparent;box-shadow:inset 0 0 0 1px #fff}
.domains{display:grid;grid-template-columns:repeat(2,minmax(0,1fr));gap:var(--s4)}
.domain:last-child:nth-child(odd){grid-column:1/-1}
.domain{border:1px solid var(--hairline);border-radius:var(--radius);background:var(--surface)}
.domain header{display:flex;justify-content:space-between;align-items:baseline;gap:var(--s3);padding:var(--s4) var(--s4) var(--s3)}
.domain header span{font-size:13px;color:var(--text-body)}
.domain header b{font:300 22px/1 var(--font-display);letter-spacing:-.02em;color:var(--text-primary)}
.domain header b small{font-size:13px;color:var(--text-muted)}
.dbar{display:flex;height:2px;margin:0 var(--s4);background:rgba(237,237,238,.08)}
.cells{display:grid;grid-template-columns:repeat(auto-fill,minmax(70px,1fr));gap:4px;padding:var(--s3) var(--s4) var(--s4)}
.cell{font:500 12px/1.2 var(--font-mono);padding:7px 8px;border-left:2px solid rgba(237,237,238,.2);background:rgba(237,237,238,.025);color:var(--text-body)}
.cell small{display:block;font:400 10px/1.3 var(--font-mono);color:var(--text-tertiary);min-height:13px}
.c-Implemented{border-left-color:var(--accent)}.c-BackendOnly{border-left-color:#fff}
.c-Stub{border-left-color:var(--warn)}.c-BlockedByKey{border-left-color:var(--fail)}.c-Planned{color:var(--text-muted)}
.b-Implemented{background:var(--accent)}.b-BackendOnly{background:#fff}.b-Stub{background:var(--warn)}.b-BlockedByKey{background:var(--fail)}.b-Planned{background:rgba(237,237,238,.2)}
.anom{margin:var(--s4) 0 0;padding:0;list-style:none;font:12px var(--font-mono);color:var(--text-muted)}
.anom li::before{content:"\\25B2  ";color:var(--warn)}
.tl,.risks{list-style:none;margin:0;padding:0}
.tl li{display:grid;grid-template-columns:92px 84px minmax(0,1fr);gap:var(--s4);padding:11px 0;border-bottom:1px solid var(--hairline);font-size:13px;align-items:baseline}
.tl time{font:12px var(--font-mono);color:var(--text-tertiary)}
.risks li{display:grid;grid-template-columns:36px 92px minmax(0,1fr);gap:var(--s4);padding:11px 0;border-bottom:1px solid var(--hairline);font-size:13px;align-items:baseline}
.sev{display:inline-flex;align-items:center;gap:8px;font-size:12px;color:var(--text-muted);white-space:nowrap}
.sev::before{content:"";width:7px;height:7px;border-radius:1px;transform:rotate(45deg);background:var(--text-tertiary)}
.sev-high::before{background:var(--fail)}.sev-medium::before{background:var(--warn)}
.sev-high{color:var(--text-body)}
.gal{display:grid;grid-template-columns:repeat(3,minmax(0,1fr));gap:var(--s4)}
.shot{margin:0;min-width:0}
.shot .frame{display:block;border:1px solid var(--hairline);border-radius:var(--radius-media);overflow:hidden;background:var(--surface);transition:border-color .3s}
.shot .frame:hover{border-color:var(--hairline-strong)}
.shot img{display:block;width:100%;height:auto;aspect-ratio:16/10;object-fit:cover;object-position:top left}
.shot figcaption{font-size:13px;margin-top:var(--s2);line-height:1.4}
.prs,.brs{list-style:none;margin:0;padding:0}
.prs li{display:grid;grid-template-columns:40px minmax(0,1fr) 64px 16px 112px 56px;gap:var(--s3);align-items:center;padding:9px 0;border-bottom:1px solid var(--hairline);font-size:13px}
.brs li{display:grid;grid-template-columns:minmax(0,1fr) auto 56px;gap:var(--s3);align-items:center;padding:9px 0;border-bottom:1px solid var(--hairline);font-size:13px}
.prs li:last-child,.brs li:last-child{border-bottom:0}
.brs li.stale{opacity:.55}
.pt{min-width:0}.pt .sub{max-width:none}
.ttl{color:var(--text-primary);white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.lbls{display:flex;gap:4px;margin-top:5px;flex-wrap:wrap}.lbls .pill{padding:2px 5px;font-size:10px}
.prs time,.brs time{font:12px var(--font-mono);color:var(--text-tertiary);text-align:right}
.add{color:var(--text-body)}.del{color:var(--text-tertiary)}
.st-pr-open::before{background:#fff;border-color:#fff}.st-pr-draft{color:var(--text-muted)}.st-pr-draft::before{border-style:dashed}
.st-pr-merged::before{background:var(--accent);border-color:var(--accent);box-shadow:var(--accent-glow)}
.st-pr-open,.st-pr-merged,.st-pr-draft{font-size:12px}
.ck{display:inline-block;font:500 12px/1 var(--font-mono);text-align:center}
.ck-success{color:var(--accent)}.ck-failure{color:var(--fail)}.ck-pending{color:var(--text-muted)}
.cc{display:inline-flex;align-items:center;gap:6px}
.cc::before{content:"";width:7px;height:7px;border-radius:1px;background:rgba(237,237,238,.25)}
.cc-success::before{background:var(--accent)}.cc-failure::before,.cc-timed_out::before,.cc-startup_failure::before{background:var(--fail)}
.cc-in_progress::before{background:transparent;box-shadow:inset 0 0 0 1px #fff}
.empty{border:1px dashed var(--hairline-strong);border-radius:var(--radius);padding:var(--s6);color:var(--text-muted);font-size:14px}
.empty b{display:block;font:300 20px/1.3 var(--font-display);color:var(--text-primary);letter-spacing:-.01em;margin-bottom:6px}
.notice{font-size:12px;color:var(--warn);margin-bottom:var(--s3)}
.toggles{display:flex;gap:var(--s2);flex-wrap:wrap;margin-bottom:var(--s4)}
.toggles .btn{display:inline-flex;align-items:center;gap:8px}
.toggles .btn em{font-style:normal;color:var(--text-primary);font-variant-numeric:tabular-nums}
.ln{display:inline-block;width:18px;height:0;border-top:2px solid}
.foot{border-top:1px solid var(--hairline);padding:var(--s10) 0 var(--s16);font-size:13px;color:var(--text-muted)}
.foot dl{display:grid;grid-template-columns:repeat(2,minmax(0,1fr));gap:var(--s5) var(--s8);margin:0}
.foot dt{font:500 12px/1.2 var(--font-ui);letter-spacing:.08em;text-transform:uppercase;color:var(--text-tertiary);margin-bottom:6px}
.foot dd{margin:0;line-height:1.6}
.errs{margin:0;padding:0;list-style:none;font:12px/1.6 var(--font-mono)}
.errs li::before{content:"\\25B2  ";color:var(--warn)}
@media (min-width:1440px){.stats{grid-template-columns:repeat(3,minmax(0,1fr))}.grid3{grid-template-columns:repeat(3,minmax(0,1fr))}.foot dl{grid-template-columns:repeat(4,minmax(0,1fr))}}
@media (min-width:1800px){:root{--container:1560px}}
@media (min-width:2600px){:root{--container:2240px}.stats,.gal{grid-template-columns:repeat(4,minmax(0,1fr))}.domains{grid-template-columns:repeat(4,minmax(0,1fr))}}
@media (max-width:1439px){.gal{grid-template-columns:repeat(2,minmax(0,1fr))}}
@media (max-width:1100px){.split,.domains{grid-template-columns:minmax(0,1fr)}.commits li{grid-template-columns:64px minmax(0,1fr) 120px}.commits .ty{display:none}}
.rv-on .rv{opacity:0;transform:translateY(10px);transition:opacity .3s ease-out,transform .3s ease-out}
.rv-on .rv.in{opacity:1;transform:none}
@media (prefers-reduced-motion:reduce){html{scroll-behavior:auto}.rv-on .rv{opacity:1;transform:none;transition:none}*{transition:none!important}}
"""

JS = """
(function(){
var d=document,h=d.documentElement,W=window;h.classList.add('js');
function all(s,r){return [].slice.call((r||d).querySelectorAll(s));}
var reduce=W.matchMedia&&W.matchMedia('(prefers-reduced-motion: reduce)').matches;
if(!reduce&&'IntersectionObserver' in W){
  var io=new IntersectionObserver(function(es){es.forEach(function(e){if(e.isIntersecting){e.target.classList.add('in');io.unobserve(e.target);}});},{rootMargin:'0px 0px -6% 0px'});
  all('.rv').forEach(function(el){if(el.getBoundingClientRect().top<W.innerHeight){el.classList.add('in');}else{io.observe(el);}});
  h.classList.add('rv-on');
}
all('.sec-h').forEach(function(hd){
  var body=hd.nextElementSibling;if(!body)return;
  var b=d.createElement('button');b.type='button';b.className='fold';b.textContent='Collapse';
  b.setAttribute('aria-expanded','true');if(body.id)b.setAttribute('aria-controls',body.id);
  b.addEventListener('click',function(){var open=b.getAttribute('aria-expanded')==='true';
    body.hidden=open;b.setAttribute('aria-expanded',open?'false':'true');b.textContent=open?'Expand':'Collapse';});
  hd.appendChild(b);
});
function val(td){var v=td.getAttribute('data-v');return v===null?td.textContent.trim():v;}
function cmp(a,b){var x=parseFloat(a),y=parseFloat(b);
  if(!isNaN(x)&&!isNaN(y)&&String(x)===String(+a)&&String(y)===String(+b))return x-y;
  return String(a).localeCompare(String(b));}
all('table[data-sortable]').forEach(function(t){
  var ths=all('th[aria-sort]',t);
  ths.forEach(function(th){var btn=th.querySelector('button');if(!btn)return;
    btn.addEventListener('click',function(){
      var col=th.cellIndex,dir=th.getAttribute('aria-sort')==='ascending'?'descending':'ascending';
      ths.forEach(function(o){o.setAttribute('aria-sort','none');});th.setAttribute('aria-sort',dir);
      var tb=t.tBodies[0],rows=[].slice.call(tb.rows);
      rows.sort(function(a,b){var r=cmp(val(a.cells[col]),val(b.cells[col]));return dir==='ascending'?r:-r;});
      rows.forEach(function(r){tb.appendChild(r);});
    });});
});
function filter(input,buttons,items,attr,counter,hay){
  var on={};
  function run(){var q=(input.value||'').trim().toLowerCase(),any=Object.keys(on).some(function(k){return on[k];}),n=0;
    items.forEach(function(it){var ok=(!q||hay(it).indexOf(q)>-1)&&(!any||on[it.getAttribute(attr)]);it.hidden=!ok;if(ok)n++;});
    if(counter)counter.textContent=n+' / '+items.length;}
  input.addEventListener('input',run);
  buttons.forEach(function(b){b.addEventListener('click',function(){var k=b.getAttribute('data-f');on[k]=!on[k];
    b.setAttribute('aria-pressed',on[k]?'true':'false');run();});});
  run();
}
var sf=d.getElementById('spec-filter');
if(sf)filter(sf,all('#specs [data-f]'),all('#spec-table tbody tr'),'data-st',d.getElementById('spec-count'),function(r){return (r.textContent+' '+all('[title]',r).map(function(e){return e.title;}).join(' ')).toLowerCase();});
var cd=d.getElementById('cmd-data');
if(cd){var D=JSON.parse(cd.textContent),boxes=all('#commands .cells');
  D.d.forEach(function(rows,i){var f=d.createDocumentFragment();
    rows.forEach(function(r){var e=d.createElement('div'),st=D.s[r[1]];
      e.className='cell c-'+st;e.setAttribute('data-st',st);e.setAttribute('data-q',(r[0]+' '+r[2]).toLowerCase());
      e.title=r[0]+' \u2014 '+st+(r[3]>-1?' ('+D.f[r[3]]+':'+r[4]+')':'');
      e.appendChild(d.createTextNode(r[0]));var m=d.createElement('small');m.textContent=r[2]||'\u00a0';e.appendChild(m);f.appendChild(e);});
    boxes[i].appendChild(f);});
  var cf=d.getElementById('cmd-filter');
  if(cf)filter(cf,all('#commands [data-f]'),all('#commands .cell'),'data-st',d.getElementById('cmd-count'),function(c){return c.getAttribute('data-q');});}
function rel(){var t=all('time.fresh');t.forEach(function(el){var ms=Date.now()-Date.parse(el.getAttribute('datetime'));if(isNaN(ms))return;
  var m=Math.max(0,Math.round(ms/60000)),txt=m<1?'just now':m<60?m+' min ago':m<2880?Math.round(m/60)+' h ago':Math.round(m/1440)+' days ago';
  el.textContent='updated '+txt;});}
rel();setInterval(rel,30000);
all('[data-series-toggle]').forEach(function(b){b.addEventListener('click',function(){
  var k=b.getAttribute('data-series-toggle'),on=b.getAttribute('aria-pressed')!=='false';
  b.setAttribute('aria-pressed',on?'false':'true');
  all('#history-svg g[data-series="'+k+'"]').forEach(function(g){g.style.display=on?'none':'';});
});});
})();
"""
