import { useEffect, useState } from "react";
import happy from "../assets/preset/pose-happy.png";
import keyboardArt from "../assets/preset/pose-keyboard.png";
import sleeping from "../assets/preset/pose-sleeping.png";
import tired from "../assets/preset/pose-tired.png";
import { usePetSetting } from "./pet-settings";

type Rotation = { enabled: boolean; seconds: number; images: { name: string; url: string }[] };
const defaults: Rotation = { enabled: true, seconds: 180, images: [] };
const presetArt: Partial<Record<string, string>> = { happy, keyboard: keyboardArt, sleeping, tired };
export const poseArt = (pose: string) => presetArt[pose];

function parse(value: unknown) {
    const saved = value as Rotation | null;
    if (saved && typeof saved.enabled === "boolean" && Number.isInteger(saved.seconds) &&
        saved.seconds >= 1 && saved.seconds <= 86399 && Array.isArray(saved.images)) return saved;
}

export function useRotation(scope: string, active: boolean, base: string, keyboard: string | null, preset: boolean) {
  const { value: rotation } = usePetSetting("rotation", scope, defaults, parse);
  const [index, setIndex] = useState(0);
  const choices = [base, keyboard || (preset ? keyboardArt : ""), ...rotation.images.map(image => image.url)].filter(Boolean);
  const count = choices.length;
  useEffect(() => {
    setIndex(0);
    if (!active || !rotation.enabled || count < 2) return;
    const timer = window.setInterval(() => {
      setIndex(current => (current + 1 + Math.floor(Math.random() * (count - 1))) % count);
    }, rotation.seconds * 1000);
    return () => window.clearInterval(timer);
  }, [active, base, rotation, count]);
  return rotation.enabled ? choices[index] || base : base;
}

async function thumbnail(file: File): Promise<string> {
  if (file.size > 20 * 1024 * 1024) throw new Error("请选择 20 MB 以内的图片");
  const bitmap = await createImageBitmap(file);
  try {
    const scale = Math.min(1, 384 / Math.max(bitmap.width, bitmap.height));
    const canvas = document.createElement("canvas");
    canvas.width = Math.max(1, Math.round(bitmap.width * scale));
    canvas.height = Math.max(1, Math.round(bitmap.height * scale));
    const ctx = canvas.getContext("2d");
    if (!ctx) throw new Error("无法处理图片");
    ctx.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
    return canvas.toDataURL("image/webp", .86);
  } finally { bitmap.close(); }
}

export function RotationPanel({ scope }: { scope: string }) {
  const setting = usePetSetting("rotation", scope, defaults, parse);
  const rotation = setting.value;
  const [minutes, setMinutes] = useState(String(Math.floor(rotation.seconds / 60)));
  const [seconds, setSeconds] = useState(String(rotation.seconds % 60));
  const [status, setStatus] = useState("");
  const [busy, setBusy] = useState(false);

  function save(value: Rotation) {
    try {
      setting.save(value);
      setStatus("已保存。");
    } catch { setStatus("保存失败。请检查本地空间或先移除一张轮换图。"); }
  }

  return <details className="quota-panel">
    <summary>随机轮换形象</summary>
    <label><input className="rotation-switch" type="checkbox" checked={rotation.enabled} disabled={busy}
      onChange={e => save({ ...rotation, enabled: e.target.checked })} /> 启用随机轮换</label>
    <form className="controls rotation-time" onSubmit={event => {
      event.preventDefault();
      const total = Number(minutes) * 60 + Number(seconds);
      if (!Number.isInteger(total) || total < 1 || total > 86399) {
        setStatus("间隔须为 1 秒到 1439 分 59 秒。"); return;
      }
      save({ ...rotation, seconds: total });
    }}>
      <label>分钟<input type="number" min="0" max="1439" required value={minutes} onChange={e => setMinutes(e.target.value)} /></label>
      <label>秒<input type="number" min="0" max="59" required value={seconds} onChange={e => setSeconds(e.target.value)} /></label>
      <button disabled={busy}>保存间隔</button>
    </form>
    <label>添加轮换图<input type="file" accept="image/png,image/jpeg,image/webp" disabled={busy} onChange={async e => {
      const file = e.currentTarget.files?.[0];
      e.currentTarget.value = "";
      if (!file) return;
      setBusy(true);
      try { save({ ...rotation, images: [...rotation.images, { name: file.name, url: await thumbnail(file) }] }); }
      catch (error) { setStatus(String(error)); }
      finally { setBusy(false); }
    }} /></label>
    {rotation.images.map((image, index) => <div className="controls rotation-image" key={index}>
      <img src={image.url} alt="" /><span>{image.name}</span>
      <button disabled={busy} onClick={() => save({ ...rotation, images: rotation.images.filter((_, i) => i !== index) })}>移除</button>
    </div>)}
    {status && <p role="status">{status}</p>}
  </details>;
}
