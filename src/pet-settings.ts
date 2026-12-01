import { useEffect, useState } from "react";

const keys = {
  bubble: "share-pet-bubble-v1",
  movement: "share-pet-movement-v1",
  rotation: "share-pet-rotation-v1",
};

type Kind = keyof typeof keys;

function storageKey(kind: Kind, scope: string) {
  return keys[kind] + ":" + scope;
}

export function forgetPetSettings(scope: string) {
  for (const kind of Object.keys(keys) as Kind[]) localStorage.removeItem(storageKey(kind, scope));
}

export function usePetSetting<T>(kind: Kind, scope: string, defaults: T, parse: (value: unknown) => T | undefined) {
  const key = storageKey(kind, scope);
  function read() {
    if (!scope) return defaults;
    try {
      const oldKey = scope.startsWith("legacy:") ? keys[kind] : "";
      const raw = localStorage.getItem(key) ?? (oldKey ? localStorage.getItem(oldKey) : null);
      return parse(JSON.parse(raw ?? "null")) ?? defaults;
    } catch { return defaults; }
  }
  const [stored, setStored] = useState(() => ({ key, value: read() }));
  const value = stored.key === key ? stored.value : read();
  useEffect(() => {
    const reload = () => setStored({ key, value: read() });
    const changed = (event: StorageEvent) => { if (event.key === key || event.key === null) reload(); };
    reload();
    window.addEventListener("storage", changed);
    return () => window.removeEventListener("storage", changed);
  }, [key]);
  function save(value: T) {
    localStorage.setItem(key, JSON.stringify(value));
    setStored({ key, value });
  }
  return { value, save };
}
