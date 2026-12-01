import { useEffect, useId, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { names, type Provider } from "./quota-panel";
import { ImageEditor, imageLabels, usePetImage, type ImageSlot } from "./image-editor";
import { poseArt } from "./rotation";
import builtinBase from "../assets/preset/dafeiyu-front.png";

type TeamRow = { slot: number; name: string; provider: Provider | null; hidden: boolean; size: number };
type DraftImages = Partial<Record<ImageSlot, string>>;

function SizeSlider({ pet, disabled, onError }: { pet: TeamRow; disabled: boolean; onError: (message: string) => void }) {
  const id = useId();
  const [size, setSize] = useState(pet.size);
  const pending = useRef<number | null>(null);
  const saving = useRef(false);
  useEffect(() => { if (!saving.current) setSize(pet.size); }, [pet.size]);
  const maximum = Math.max(pet.size, Math.min(65535, screen.availWidth - 24, screen.availHeight - 128));

  async function apply(value: number) {
    setSize(value);
    pending.current = value;
    if (saving.current) return;
    saving.current = true;
    onError("");
    try {
      while (pending.current !== null) {
        const next = pending.current;
        pending.current = null;
        await invoke("team_resize", { slot: pet.slot, size: next });
      }
    } catch (error) {
      pending.current = null;
      setSize(pet.size);
      onError(String(error));
    } finally { saving.current = false; }
  }

  return <div className="pet-size">
    <label htmlFor={id}>显示大小</label>
    <input id={id} type="range" min="1" max={maximum} value={size} aria-valuetext={size + " 像素"}
      disabled={disabled} onChange={e => void apply(e.target.valueAsNumber)} />
    <output htmlFor={id}>{size} px</output>
  </div>;
}

function NewPetForm({ disabled, base, builtin, revision, create }: {
  disabled: boolean;
  base: string;
  builtin: boolean;
  revision: object;
  create: (name: string, provider: Provider | null, preset: boolean, images: DraftImages) => Promise<boolean>;
}) {
  const [name, setName] = useState("");
  const [provider, setProvider] = useState<Provider | null>(null);
  const [slot, setSlot] = useState<ImageSlot>("normal");
  const [preset, setPreset] = useState(true);
  const [images, setImages] = useState<DraftImages>({});
  const [inherited, setInherited] = useState<{ slot: ImageSlot; revision: object; image: string } | null>(null);
  const [cutout, setCutout] = useState(true);
  const [processing, setProcessing] = useState(false);
  const [error, setError] = useState("");
  const prepare = usePetImage();
  const blocked = disabled || processing;
  const image = images[slot];
  const inheritedImage = !preset && inherited?.slot === slot && inherited.revision === revision ? inherited.image : "";
  const preview = image || images.normal || inheritedImage ||
    ((preset || builtin) && poseArt(slot === "bored" ? "keyboard" : slot)) || (preset ? builtinBase : base);

  useEffect(() => {
    if (preset || slot === "normal" || image || images.normal) return;
    let current = true;
    void invoke<{ image: string; custom: boolean }>("pose_preview", { pose: slot }).then(pose => {
      if (current && pose.custom) setInherited({ slot, revision, image: pose.image });
    }).catch(() => {});
    return () => { current = false; };
  }, [preset, slot, revision, image, images.normal]);

  async function selectImage(file: File) {
    setProcessing(true);
    setError("");
    try {
      const png = await prepare(file, cutout);
      setImages(current => ({ ...current, [slot]: png }));
    } catch (error) {
      setError(String(error) + (cutout ? " 可取消自动抠图并重新上传，保留原图。" : ""));
    } finally { setProcessing(false); }
  }

  return <form className="new-pet-form" onSubmit={async e => {
    e.preventDefault();
    if (blocked || error || !(await create(name, provider, preset, images))) return;
    setName("");
    setImages({});
    setSlot("normal");
    setError("");
  }}>
    <h3>新建桌宠</h3>
    <div className="quota-actions">
      <label>名称（可选）<input disabled={blocked} value={name} onChange={e => setName(e.target.value)} /></label>
      <label>额度绑定<select disabled={blocked} value={provider ?? ""}
        onChange={e => setProvider((e.target.value || null) as Provider | null)}>
        <option value="">跟随主厂商</option>
        {(Object.keys(names) as Provider[]).map(id => <option key={id} value={id}>{names[id]}</option>)}
      </select></label>
      <label>起始形象<select disabled={blocked} value={preset ? "preset" : "main"}
        onChange={e => setPreset(e.target.value === "preset")}>
        <option value="preset">大肥鱼预设</option>
        <option value="main">沿用主宠形象</option>
      </select></label>
    </div>
    <details>
      <summary>自定义形象{Object.values(images).some(Boolean) ? "（已选图片）" : ""}</summary>
      <label>形象类型<select value={slot} disabled={blocked} onChange={e => setSlot(e.target.value as ImageSlot)}>
        {(Object.keys(imageLabels) as ImageSlot[]).map(key =>
          <option key={key} value={key}>{imageLabels[key]}{images[key] ? "（已选）" : ""}</option>)}
      </select></label>
      <label><input className="rotation-switch" type="checkbox" checked={cutout} disabled={blocked}
        onChange={e => setCutout(e.target.checked)} /> 自动抠图</label>
      <label>上传图片<input type="file" accept="image/png,image/jpeg,image/webp" disabled={blocked} onChange={e => {
        const file = e.currentTarget.files?.[0];
        e.currentTarget.value = "";
        if (file) void selectImage(file);
      }} /></label>
      <div className="portrait"><img src={preview} alt={imageLabels[slot] + "预览"} /></div>
      {image && <button type="button" disabled={blocked}
        onClick={() => setImages(current => ({ ...current, [slot]: undefined }))}>移除这张图</button>}
      {processing && <p role="status">正在处理图片…</p>}
      {error && <>
        <p role="alert">{error}</p>
        <button type="button" disabled={blocked} onClick={() => setError("")}>放弃这次上传</button>
      </>}
    </details>
    <button className="primary" type="submit" disabled={blocked || Boolean(error)}>创建桌宠</button>
  </form>;
}

export function TeamPanel({ base, revision, builtin }: { base: string; revision: object; builtin: boolean }) {
  const [pets, setPets] = useState<TeamRow[]>([]);
  const [editing, setEditing] = useState<{ slot: number; name: string } | null>(null);
  const [removing, setRemoving] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    let active = true;
    let latest = 0;
    async function refresh() {
      const id = ++latest;
      try {
        const rows = await invoke<TeamRow[]>("team_report");
        if (active && id === latest) setPets(rows);
      } catch (failure) {
        if (active && id === latest) setError(String(failure));
      }
    }
    const listener = listen("desk-changed", () => { void refresh(); });
    void listener.then(() => { if (active) return refresh(); }).catch(failure => { if (active) setError(String(failure)); });
    return () => { active = false; void listener.then(off => off()).catch(() => {}); };
  }, []);

  async function execute(command: string, argument: Record<string, unknown>) {
    setBusy(true);
    setError("");
    try {
      await invoke(command, argument);
      if (command === "team_rename") setEditing(null);
      return true;
    } catch (failure) {
      setError(String(failure));
      return false;
    } finally {
      setBusy(false);
    }
  }

  function update(pet: TeamRow, nextProvider: Provider | null, hidden: boolean) {
    void execute("team_set", { slot: pet.slot, entry: { provider: nextProvider, hidden } });
  }

  return <details className="quota-panel team-panel" open>
    <summary>桌宠小队{pets.length ? `（${pets.length}/6）` : ""}</summary>
    {pets.map(pet => <section className="quota-account" key={pet.slot}>
      <div className="controls pet-heading">
        <h3>{pet.name}{pet.slot === 0 && <small> · 主宠</small>}</h3>
        {editing?.slot !== pet.slot && <button type="button" disabled={busy}
          aria-label={`重命名 ${pet.name}${pet.slot === 0 ? "（主宠）" : ""}`}
          onClick={() => { setError(""); setEditing({ slot: pet.slot, name: pet.name }); }}>重命名</button>}
      </div>
      {editing?.slot === pet.slot && <form className="controls" onSubmit={e => {
        e.preventDefault();
        void execute("team_rename", { slot: pet.slot, name: editing.name });
      }}>
        <label>桌宠名称<input required autoFocus value={editing.name} disabled={busy}
          onChange={e => setEditing({ slot: pet.slot, name: e.target.value })} /></label>
        <button type="submit" disabled={busy}>保存名称</button>
        <button type="button" disabled={busy} onClick={() => { setError(""); setEditing(null); }}>取消</button>
        {error && <p role="alert">{error}</p>}
      </form>}
      <div className="quota-actions">
        <label>额度绑定<select aria-label={pet.name + "额度绑定"} disabled={busy} value={pet.provider ?? ""}
          onChange={e => update(pet, (e.target.value || null) as Provider | null, pet.hidden)}>
          <option value="">跟随主厂商</option>
          {(Object.keys(names) as Provider[]).map(id => <option key={id} value={id}>{names[id]}</option>)}
        </select></label>
        <button disabled={busy} onClick={() => update(pet, pet.provider, !pet.hidden)}>{pet.hidden ? "显示" : "隐藏"}</button>
        <button disabled={busy} onClick={() => void execute("team_recall", { slot: pet.slot })}>召回</button>
        {pet.slot !== 0 && <button className="danger" disabled={busy}
          aria-label={`删除 ${pet.name}`} onClick={() => setRemoving(pet.slot)}>删除</button>}
      </div>
      <SizeSlider pet={pet} disabled={busy} onError={setError} />
      {pet.slot === 0 && <details>
        <summary>编辑主宠形象</summary>
        <ImageEditor base={base} revision={revision} blocked={busy} />
      </details>}
      {removing === pet.slot && <>
        <p>删除「{pet.name}」？</p>
        <div className="controls">
          <button onClick={() => setRemoving(null)}>取消</button>
          <button className="danger" disabled={busy} onClick={() => {
            setRemoving(null);
            void execute("team_remove", { slot: pet.slot });
          }}>确认删除</button>
        </div>
      </>}
    </section>)}
    <NewPetForm disabled={busy || pets.length === 0 || pets.length >= 6} base={base} builtin={builtin} revision={revision}
      create={(name, provider, preset, images) => execute("team_add", { name, provider, preset, images })} />
    {error && !editing && <p role="status">{error}</p>}
  </details>;
}
