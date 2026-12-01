import { useCallback, useEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useBubble } from "./bubble";
import { QuotaPanel, names, type Provider } from "./quota-panel";
import { TeamPanel } from "./team-panel";
import { poseArt, useRotation } from "./rotation";
import { useMovement } from "./movement";
import { ShareWizard } from "./share-wizard";
import "./style.css";

type Pet = { image: string; config: { name: string; author: string; size: number; bubbles: boolean } };
type Member = Pet["config"] & { provider: Provider | null };
type Card = { id: string; file: string; bytes: number; pet: Pet; members: Member[] | null };
type ExportedTeam = { file: string; sha256: string };
type Desk = { pet: Pet; sleeping: boolean; passthrough: boolean; preview: Card | null; issue: string | null;
  pose: string; quota_alert: string | null; balance: [string, string, boolean] | null; custom_pose: boolean;
  builtin_art: boolean; main_pet: boolean;
  settings_key: string;
  keyboard: string | null;
  expected_hash: string | null; wizard: Provider[] };
const poseMarker: Record<string, string> = { happy: "♥", bored: "…", tired: "↓", starving: "!", sleeping: "Zz" };
const panel = new URLSearchParams(location.search).has("settings");
document.body.className = panel ? "panel" : "desktop";

function AutostartSetting() {
  const [enabled, setEnabled] = useState<boolean>();
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");
  useEffect(() => {
    void invoke<boolean>("autostart_enabled").then(setEnabled).catch(error => setError(String(error)));
  }, []);

  async function save(next: boolean) {
    setSaving(true);
    setError("");
    try {
      await invoke("set_autostart", { enabled: next });
      setEnabled(next);
    } catch (error) { setError(String(error)); }
    finally { setSaving(false); }
  }

  return <section className="quota-panel">
    <label><input type="checkbox" className="rotation-switch" checked={enabled ?? false} disabled={saving || enabled === undefined}
      onChange={e => void save(e.target.checked)} /> 开机自启动</label>
    {error && <p role="alert">{error}</p>}
  </section>;
}

function App() {
  const [desk, setDesk] = useState<Desk | null>(null);
  const [fittedSize, setFittedSize] = useState<{ requested: number; actual: number }>();
  const requestedSize = desk?.pet.config.size;
  useEffect(() => {
    if (panel || !requestedSize) return;
    let current = true;
    void invoke<number>("fit_pet", { size: requestedSize }).then(actual => {
      if (current) setFittedSize({ requested: requestedSize, actual });
    }).catch(() => {});
    return () => { current = false; };
  }, [requestedSize]);
  const scope = panel ? "" : desk?.settings_key ?? "";
  const rotated = useRotation(scope, !panel && desk?.pose === "normal", desk?.pet.image ?? "", desk?.keyboard ?? null,
    Boolean(desk?.builtin_art || desk?.main_pet));
  const [message, setMessage] = useState("");
  const [busy, setBusy] = useState(false);
  const [exported, setExported] = useState<ExportedTeam | null>(null);
  const [bubbleMode, setBubbleMode] = useState<"manual" | "auto" | null>(null);
  const bubbleTimer = useRef<number | undefined>(undefined);
  const sequence = useRef(0);
  const pointer = useRef<{ x: number; y: number } | null>(null);
  const hovering = useRef(false);
  const dragged = useRef(false);
  useEffect(() => {
    const reset = () => { pointer.current = null; hovering.current = false; };
    window.addEventListener("blur", reset);
    return () => window.removeEventListener("blur", reset);
  }, []);
  const petButton = useRef<HTMLButtonElement | null>(null);
  const bubble = useBubble(scope);
  const { movement } = useMovement(scope);
  const pose = desk?.pose;
  const passthrough = desk?.passthrough;
  const showBubble = useCallback((mode: "manual" | "auto") => {
    setBubbleMode(mode);
    window.clearTimeout(bubbleTimer.current);
    bubbleTimer.current = window.setTimeout(() => setBubbleMode(null), 8000);
  }, []);
  useEffect(() => () => window.clearTimeout(bubbleTimer.current), []);
  const hasBalance = Boolean(desk?.balance);
  const quotaAlert = desk?.quota_alert;
  const autoBubble = desk?.pet.config.bubbles === true;
  useEffect(() => {
    if (!panel && autoBubble && (hasBalance || quotaAlert)) showBubble("auto");
  }, [autoBubble, hasBalance, quotaAlert, showBubble]);
  const refresh = useCallback(async () => {
    const request = ++sequence.current;
    const next = await invoke<Desk>("snapshot");
    if (sequence.current === request) {
      setDesk(next);
      if (next.preview || next.issue) setMessage("");
    }
  }, []);

  useEffect(() => {
    let disposed = false;
    const subscription = listen("desk-changed", () => {
      if (!disposed) void refresh().catch(e => setMessage(String(e)));
    });
    void subscription.then(() => { if (!disposed) return refresh(); }).catch(e => setMessage(String(e)));
    return () => { disposed = true; void subscription.then(off => off()).catch(() => {}); };
  }, [refresh]);

  useEffect(() => {
    if (panel || !movement.enabled || passthrough !== false ||
        (pose === "sleeping" && !movement.asleep) || (pose === "tired" && !movement.resting)) return;
    let active = true;
    let right = false;
    let timer: number;
    function schedule() {
      const seconds = movement.seconds + (movement.random ? 1 + Math.floor(Math.random() * movement.seconds) : 0);
      timer = window.setTimeout(async () => {
        await walk();
        if (active) schedule();
      }, seconds * 1000);
    }
    async function walk() {
      const button = petButton.current;
      if (!active || !button || hovering.current || pointer.current || matchMedia("(prefers-reduced-motion: reduce)").matches) return;
      right = !right;
      button.dataset.walk = right ? "right" : "left";
      try {
        for (let step = 0; step < 8 && active && !hovering.current && !pointer.current; step++) {
          if (!(await invoke<boolean>("walk_step", { right }))) break;
          await new Promise(resolve => window.setTimeout(resolve, 46));
        }
      } catch {
        // A display or window can disappear during a walk.
      } finally {
        delete button.dataset.walk;
      }
    }
    schedule();
    return () => { active = false; window.clearTimeout(timer); };
  }, [movement, pose, passthrough]);

  async function action(command: string, args?: Record<string, unknown>) {
    setBusy(true);
    setMessage("");
    try {
      const result = await invoke(command, args);
      if (command === "export_pack" && result) setMessage("宠物包已保存。");
      if (command === "export_team" && result) setExported(result as ExportedTeam);
      if (command === "finish_preview" && args?.install && result === true) setMessage("已安装到桌面。");
    } catch (e) {
      setMessage(String(e));
    } finally {
      setBusy(false);
    }
  }

  if (!desk) return <p role="status">{message || (panel ? "正在读取桌宠…" : "")}</p>;
  if (!panel) {
    const art = (desk.builtin_art || desk.main_pet) && !desk.custom_pose && desk.pose !== "normal" ? poseArt(desk.pose) : undefined;
    return (
    <main className="stage" onContextMenu={e => { e.preventDefault(); void action("context_menu"); }}>
      {(bubbleMode === "manual" || (bubbleMode === "auto" && autoBubble && (hasBalance || quotaAlert))) &&
        <div className="quota-alert" style={{ backgroundImage: `url("${bubble.image}")` }} role="status">
          {desk.balance && <><span>{desk.balance[0]}{desk.balance[2] ? " · 上次数据" : ""}</span><strong>{desk.balance[1]}</strong></>}
          {desk.quota_alert && <span>{desk.quota_alert}</span>}
          {!hasBalance && !quotaAlert && <span>未连接额度服务</span>}
        </div>}
      <button ref={petButton} className={"pet" + (desk.custom_pose || art ? "" : " pose-" + desk.pose)}
        aria-label={desk.pet.config.name + "，单击查看额度"} title="单击查看额度 · 拖动移动 · 右键菜单"
        onPointerEnter={() => { hovering.current = true; }}
        onPointerLeave={() => { hovering.current = false; }}
        onPointerDown={e => {
          if (!e.isPrimary || e.button !== 0) return;
          dragged.current = false;
          e.currentTarget.setPointerCapture(e.pointerId);
          pointer.current = { x: e.screenX, y: e.screenY };
        }}
        onPointerMove={e => {
          const start = pointer.current;
          if (start && (e.buttons & 1) && Math.hypot(e.screenX - start.x, e.screenY - start.y) > 3) {
            pointer.current = null;
            dragged.current = true;
            if (e.currentTarget.hasPointerCapture(e.pointerId)) e.currentTarget.releasePointerCapture(e.pointerId);
            void action("drag").finally(() => { pointer.current = null; hovering.current = false; });
          }
        }}
        onPointerUp={() => { pointer.current = null; }}
        onPointerCancel={() => { pointer.current = null; hovering.current = false; }}
        onLostPointerCapture={() => { pointer.current = null; }}
        onClick={e => {
          if (e.detail > 0 && dragged.current) return;
          if (e.detail <= 1) {
            showBubble("manual");
            void invoke("pet_activity").catch(() => {});
          }
          if (desk.sleeping || e.detail > 1 || matchMedia("(prefers-reduced-motion: reduce)").matches) return;
          e.currentTarget.animate(
            [{ transform: "translateY(0)" }, { transform: "translateY(-13px) scale(1.04,.96)" }, { transform: "translateY(0)" }],
            { duration: 380, easing: "ease-out" },
          );
        }}
        onKeyDown={e => { if (e.key === "Enter") void action("settings"); }}>
        {!desk.custom_pose && !art && poseMarker[desk.pose] && <span className="dream" aria-hidden="true">{poseMarker[desk.pose]}</span>}
        <img src={desk.pose === "normal" ? rotated : art || desk.pet.image} draggable={false} alt=""
          width={fittedSize && fittedSize.requested === requestedSize ? fittedSize.actual : desk.pet.config.size} />
      </button>
      {message && <small role="alert">{message}</small>}
    </main>
  );
  }
  const card = desk.preview;
  const pet = card?.pet ?? desk.pet;
  return <main className="sheet">
    <header><span className="brand" aria-hidden="true">●</span><strong>Share Pet</strong></header>
    {card && <h1>{card.members ? "安装桌宠小队？" : "安装这只桌宠？"}</h1>}
    <div className="portrait"><img src={pet.image} alt={pet.config.name + "的预览"} /></div>
    {card && <h2>{pet.config.name}</h2>}
    {card ? <>
      <dl><dt>作者（分享者自填）</dt><dd>{pet.config.author}</dd>
        <dt>文件</dt><dd>{card.file}</dd><dt>包大小</dt><dd>{(card.bytes / 1024).toFixed(1)} KiB</dd>
        <dt>形象大小 / 气泡</dt><dd>{pet.config.size} px / {pet.config.bubbles ? "开启" : "关闭"}</dd></dl>
      {card.members && <ul className="share-members">{card.members.map((member, i) =>
        <li key={i}><strong>{member.name}</strong> · {member.author} · {member.size} px · 气泡{member.bubbles ? "开启" : "关闭"} · {member.provider ? names[member.provider] : "聚合"}</li>)}</ul>}
      <p>{card.members ? "确认后切换当前桌宠小队，沿用本机已有的额度连接。" : "确认后替换当前桌宠。可先取消，导出现有桌宠留存。"}</p>
      <div className="actions"><button disabled={busy} onClick={() => void action("finish_preview", { id: card.id, install: false })}>取消</button>
        <button className="primary" disabled={busy} onClick={() => void action("finish_preview", { id: card.id, install: true })}>确认安装</button></div>
    </> : desk.expected_hash ? <section className="quota-panel">
      <h2>打开分享包</h2>
      <p>选择从分享页下载的原始 .petpack 文件。</p>
      <div className="controls"><button disabled={busy} onClick={() => void action("cancel_share")}>取消</button>
        <button className="primary" disabled={busy} onClick={() => void action("pick_pack")}>选择文件</button></div>
    </section> : desk.wizard.length ? <ShareWizard providers={desk.wizard} done={() => void action("finish_wizard")} /> : <>
      <TeamPanel revision={desk} />
      <p>拖动桌宠移动，右键打开菜单。可从系统托盘召回小队或恢复鼠标交互。</p>
      <div className="actions"><button disabled={busy} onClick={() => void action("pick_pack")}>打开宠物包</button>
        <button disabled={busy} onClick={() => void action("export_pack")}>导出宠物包</button>
        <button className="primary" disabled={busy} onClick={() => void action("export_team")}>导出小队包</button></div>
      {exported && <p role="status">已保存 {exported.file}。分享页校验和 <code>{exported.sha256}</code></p>}
      <QuotaPanel />
      <AutostartSetting />
    </>}
    <div role="status">{message || desk.issue}</div>
  </main>;
}

createRoot(document.getElementById("root")!).render(<App />);
