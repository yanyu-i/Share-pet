import { useEffect, useState } from "react";

const key = "share-pet-bubble-v1";
const presets = [
  ["hearts", "粉色爱心"], ["crystal", "梦幻水晶"], ["sakura", "樱花灯笼"],
  ["sleep", "熟睡小龙"], ["moon", "月亮云朵"], ["burst", "漫画惊叹"],
];

const defaults = { selected: "hearts", customImage: "" };

function read(): typeof defaults {
  try {
    const saved = JSON.parse(localStorage.getItem(key) ?? "null");
    if (saved && typeof saved.selected === "string" && typeof saved.customImage === "string") return saved;
  } catch { /* A missing or invalid setting uses the default. */ }
  return defaults;
}

export function useBubble() {
  const [style, setStyle] = useState(read);
  const [error, setError] = useState("");
  const [loading, setLoading] = useState(false);
  useEffect(() => {
    const update = (e: StorageEvent) => { if (e.key === key || e.key === null) setStyle(read()); };
    window.addEventListener("storage", update);
    return () => window.removeEventListener("storage", update);
  }, []);

  function save(selected: string, customImage = style.customImage) {
    const next = { selected, customImage };
    try {
      localStorage.setItem(key, JSON.stringify(next));
      setStyle(next);
      setError("");
    } catch { setError("无法保存气泡样式，请重试。"); }
  }

  async function upload(file: File) {
    setLoading(true);
    try {
      if (!["image/png", "image/jpeg", "image/webp"].includes(file.type) || file.size > 8 * 1024 * 1024) throw new Error();
      const bitmap = await createImageBitmap(file, { resizeWidth: 640, resizeHeight: 300 });
      try {
        const canvas = document.createElement("canvas");
        canvas.width = bitmap.width;
        canvas.height = bitmap.height;
        const context = canvas.getContext("2d");
        if (!context) throw new Error();
        context.drawImage(bitmap, 0, 0);
        save("custom", canvas.toDataURL("image/png"));
      } finally { bitmap.close(); }
    } catch { setError("请选择可读取且不超过 8 MiB 的 PNG、JPEG 或 WebP 图片。"); }
    finally { setLoading(false); }
  }

  const hasCustom = /^data:image\/png;base64,[A-Za-z0-9+/=]+$/.test(style.customImage);
  const preset = presets.some(([id]) => id === style.selected) ? style.selected : "hearts";
  const custom = hasCustom && style.selected === "custom";
  return { image: custom ? style.customImage : "/bubbles/" + preset + ".png", preset, custom, hasCustom, save, upload, loading, error };
}

export function BubblePanel({ image, preset, custom, hasCustom, save, upload, loading, error }: ReturnType<typeof useBubble>) {
  return <details className="quota-panel">
    <summary>额度气泡样式</summary>
    <label>样式<select value={custom ? "custom" : preset} disabled={loading} onChange={e => save(e.target.value)}>
      {presets.map(([id, name]) => <option key={id} value={id}>{name}</option>)}
      {hasCustom && <option value="custom">自定义图片</option>}
    </select></label>
    <div className="bubble-sample" style={{ backgroundImage: `url("${image}")` }}>额度预览</div>
    <label>上传自定义背景<input type="file" accept="image/png,image/jpeg,image/webp" disabled={loading}
      onChange={e => {
        const file = e.currentTarget.files?.[0];
        if (file) void upload(file);
        e.currentTarget.value = "";
      }} /></label>
    <p>样式应用于本机所有桌宠。建议使用横向图片，把中间留给额度文字。</p>
    {error && <p role="alert">{error}</p>}
  </details>;
}
