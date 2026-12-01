import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { poseArt } from "./rotation";

export const imageLabels = {
  normal: "基础形象", bored: "敲键盘", happy: "额度提升 · 端饭碗",
  sleeping: "额度耗尽 · 睡觉", tired: "定时休息 · 累趴",
};
export type ImageSlot = keyof typeof imageLabels;
type PosePreview = { image: string; custom: boolean; preset_art: boolean };

function asDataUrl(blob: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result));
    reader.onerror = () => reject(new Error("读取 PNG 预览失败"));
    reader.readAsDataURL(blob);
  });
}

export function usePetImage() {
  const worker = useRef<Worker | null>(null);
  useEffect(() => () => { worker.current?.terminate(); worker.current = null; }, []);

  async function prepare(file: File, cutout: boolean): Promise<string> {
    const png = await new Promise<Blob>((resolve, reject) => {
      worker.current ??= new Worker(new URL("./cutout.worker.ts", import.meta.url), { type: "module" });
      worker.current.onmessage = ({ data }: MessageEvent<{ png: Blob } | { error: string }>) => {
        if ("error" in data) reject(new Error(data.error));
        else resolve(data.png);
      };
      worker.current.onerror = () => {
        worker.current?.terminate();
        worker.current = null;
        reject(new Error("离线图像处理未能启动。"));
      };
      worker.current.postMessage({ file, cutout });
    });
    return asDataUrl(png);
  }

  return prepare;
}

export function ImageEditor({ petSlot, revision, blocked }: { petSlot: number; revision: object; blocked: boolean }) {
  const [open, setOpen] = useState(false);
  const [slot, setSlot] = useState<ImageSlot>("normal");
  const [pose, setPose] = useState<PosePreview | null>(null);
  const [candidate, setCandidate] = useState("");
  const [running, setRunning] = useState(false);
  const [notice, setNotice] = useState("");
  const [cutout, setCutout] = useState(true);
  const prepare = usePetImage();
  const fileInput = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    setPose(null);
    if (!open) return;
    let current = true;
    invoke<PosePreview>("pose_preview", { slot: petSlot, pose: slot === "normal" ? null : slot })
      .then(value => { if (current) setPose(value); })
      .catch(error => { if (current) setNotice(String(error)); });
    return () => { current = false; };
  }, [open, petSlot, revision, slot]);

  async function pick(file: File) {
    setNotice("正在本地处理图像…");
    setRunning(true);
    try {
      setCandidate(await prepare(file, cutout));
      setNotice("预览已生成，确认后应用。");
    } catch (error) {
      setNotice(String(error));
    } finally {
      setRunning(false);
    }
  }

  async function apply(png: string | null) {
    setRunning(true);
    try {
      await invoke("set_pet_image", { slot: petSlot, pose: slot === "normal" ? null : slot, png });
      setCandidate("");
      setNotice(png ? "形象已保存。" : "已恢复默认状态形象。");
    } catch (error) {
      setNotice(String(error));
    } finally {
      setRunning(false);
    }
  }

  const preview = candidate || (pose?.preset_art && !pose.custom && poseArt(slot === "bored" ? "keyboard" : slot)) || pose?.image;
  return <details className="image-editor quota-panel" onToggle={e => setOpen(e.currentTarget.open)}>
    <summary>编辑桌宠形象</summary>
    <div className="controls">
      <button className="primary" disabled={running || !!candidate || blocked}
        onClick={() => fileInput.current?.click()}>上传图片</button>
      <label>形象类型 <select value={slot} disabled={running || !!candidate || blocked}
        onChange={e => { setSlot(e.target.value as ImageSlot); setNotice(""); }}>
        {(Object.keys(imageLabels) as ImageSlot[]).map(key => <option key={key} value={key}>{imageLabels[key]}</option>)}
      </select></label>
    </div>
    <label><input type="checkbox" className="rotation-switch" checked={cutout} disabled={running || !!candidate || blocked}
      onChange={e => setCutout(e.target.checked)} /> 自动抠图</label>
    <input ref={fileInput} hidden type="file" accept="image/png,image/jpeg,image/webp"
      disabled={running || !!candidate || blocked} onChange={e => {
        const file = e.currentTarget.files?.[0];
        e.currentTarget.value = "";
        if (file) void pick(file);
      }} />
    {preview && <div className="portrait">
      <img src={preview} alt={imageLabels[slot] + "预览"} />
    </div>}
    <div className="controls">
      {candidate && <>
        <button className="primary" disabled={running || blocked} onClick={() => void apply(candidate)}>应用形象</button>
        <button disabled={running} onClick={() => { setCandidate(""); setNotice(""); }}>丢弃预览</button>
      </>}
      {!candidate && slot !== "normal" && pose?.custom &&
        <button disabled={running || blocked} onClick={() => void apply(null)}>恢复默认状态形象</button>}
    </div>
    <p role="status">{notice || (slot !== "normal" && (pose?.custom ? "使用自定义图像。" : "使用默认状态形象。"))}</p>
  </details>;
}
