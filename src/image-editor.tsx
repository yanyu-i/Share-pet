import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { poseArt } from "./rotation";

const labels = {
  base: "正常站姿", bored: "敲键盘", happy: "额度提升 · 端饭碗",
  sleeping: "额度耗尽 · 睡觉", tired: "定时休息 · 累趴",
};
type Slot = keyof typeof labels;
type PosePreview = { image: string; custom: boolean };

function asDataUrl(blob: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result));
    reader.onerror = () => reject(new Error("读取 PNG 预览失败"));
    reader.readAsDataURL(blob);
  });
}

export function ImageEditor({ base, revision, blocked }: { base: string; revision: object; blocked: boolean }) {
  const [slot, setSlot] = useState<Slot>("base");
  const [pose, setPose] = useState<PosePreview | null>(null);
  const [candidate, setCandidate] = useState("");
  const [running, setRunning] = useState(false);
  const [notice, setNotice] = useState("");
  const worker = useRef<Worker | null>(null);
  const fileInput = useRef<HTMLInputElement | null>(null);

  useEffect(() => () => { worker.current?.terminate(); worker.current = null; }, []);

  useEffect(() => {
    setPose(null);
    if (slot === "base") return;
    let current = true;
    invoke<PosePreview>("pose_preview", { pose: slot })
      .then(value => { if (current) setPose(value); })
      .catch(error => { if (current) setNotice(String(error)); });
    return () => { current = false; };
  }, [revision, slot]);

  function pick(file: File) {
    setNotice("正在本地处理图像…");
    setRunning(true);
    try {
      worker.current ??= new Worker(new URL("./cutout.worker.ts", import.meta.url), { type: "module" });
      worker.current.onmessage = async ({ data }: MessageEvent<{ png: Blob } | { error: string }>) => {
        try {
          if ("error" in data) throw new Error(data.error);
          setCandidate(await asDataUrl(data.png));
          setNotice("预览已生成，确认后应用。");
        } catch (error) {
          setNotice(String(error));
        } finally {
          setRunning(false);
        }
      };
      worker.current.onerror = () => {
        worker.current?.terminate();
        worker.current = null;
        setNotice("离线抠图运行库未能启动。");
        setRunning(false);
      };
      worker.current.postMessage(file);
    } catch (error) {
      setNotice(String(error));
      setRunning(false);
    }
  }

  async function apply(png: string | null) {
    setRunning(true);
    try {
      await invoke("set_pet_image", { pose: slot === "base" ? null : slot, png });
      setCandidate("");
      setNotice(png ? "形象已保存。" : "已恢复基础形象。");
    } catch (error) {
      setNotice(String(error));
    } finally {
      setRunning(false);
    }
  }

  return <section className="image-editor" aria-label="自定义主宠形象">
    <div className="controls">
      <button className="primary" disabled={running || !!candidate || blocked}
        onClick={() => fileInput.current?.click()}>上传图片</button>
      <label>主宠形象 <select value={slot} disabled={running || !!candidate || blocked}
        onChange={e => { setSlot(e.target.value as Slot); setNotice(""); }}>
        {(Object.keys(labels) as Slot[]).map(key => <option key={key} value={key}>{labels[key]}</option>)}
      </select></label>
    </div>
    <input ref={fileInput} hidden type="file" accept="image/png,image/jpeg,image/webp"
      disabled={running || !!candidate || blocked} onChange={e => {
        const file = e.currentTarget.files?.[0];
        e.currentTarget.value = "";
        if (file) pick(file);
      }} />
    {(candidate || slot !== "base") && <div className="portrait">
      <img src={candidate || (pose?.custom ? pose.image : poseArt(slot === "bored" ? "keyboard" : slot)) || base} alt={labels[slot] + "预览"} />
    </div>}
    <div className="controls">
      {candidate && <>
        <button className="primary" disabled={running || blocked} onClick={() => void apply(candidate)}>应用形象</button>
        <button disabled={running} onClick={() => { setCandidate(""); setNotice(""); }}>丢弃预览</button>
      </>}
      {!candidate && slot !== "base" && pose?.custom &&
        <button disabled={running || blocked} onClick={() => void apply(null)}>恢复默认状态形象</button>}
    </div>
    <p role="status">{notice || (slot !== "base" && (pose?.custom ? "使用自定义图像。" : "使用默认状态形象。"))}</p>
  </section>;
}
