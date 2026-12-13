import { create } from "zustand";
import { studio } from "../api/studio";
import { messageOf } from "../lib/notify";

/**
 * Uploads in progress. They live outside any page, so moving around the app does not stop them.
 * The browser sends each file straight to private storage with a link that only fits that file.
 */
export type Upload = { key: string; project: string; asset?: string; file: File; percent: number; error?: string };

const TYPES: Record<string, string> = { mp4: "video/mp4", mov: "video/quicktime", m4v: "video/x-m4v", webm: "video/webm", mkv: "video/x-matroska" };
/** Some browsers give no type for MOV and MKV files, so the name decides. */
const typeOf = (name: string) => TYPES[name.split(".").pop()?.toLowerCase() ?? ""];
export const ACCEPT = Object.keys(TYPES).map((t) => `.${t}`).join(",");

const running = new Map<string, XMLHttpRequest>();
export const useUploads = create<{ items: Upload[] }>(() => ({ items: [] }));
const change = (key: string, v: Partial<Upload>) => useUploads.setState((s) => ({ items: s.items.map((u) => (u.key === key ? { ...u, ...v } : u)) }));
const drop = (key: string) => useUploads.setState((s) => ({ items: s.items.filter((u) => u.key !== key) }));

/** Why this file cannot be uploaded, or null when it can. The server checks again. */
export function refuse(file: File, maxBytes: number): string | null {
  if (!typeOf(file.name)) return `${file.name} is not a video this studio can open. Use MP4, MOV, M4V, MKV or WebM.`;
  if (file.size > maxBytes) return `${file.name} is larger than ${Math.round(maxBytes / 1024 ** 2)} MB.`;
  return file.size ? null : `${file.name} is empty.`;
}

function put(key: string, url: string, type: string, file: File): Promise<void> {
  return new Promise((ok, fail) => {
    const x = new XMLHttpRequest(); // fetch cannot report upload progress
    running.set(key, x);
    x.open("PUT", url);
    x.setRequestHeader("content-type", type);
    x.upload.onprogress = (e) => change(key, { percent: Math.round((e.loaded / e.total) * 100) });
    x.onload = () => (x.status < 300 ? ok() : fail(new Error("The storage refused this upload. Try again.")));
    x.onerror = () => fail(new Error("The connection dropped. Try again."));
    x.onabort = () => fail(new DOMException("", "AbortError"));
    x.send(file);
  });
}

async function run(u: Upload): Promise<void> {
  let asset: string | undefined;
  try {
    const made = await studio.addAsset(u.project, u.file.name, typeOf(u.file.name), u.file.size);
    asset = made.id;
    change(u.key, { asset });
    await put(u.key, made.upload_url, made.content_type, u.file);
    await studio.uploaded(asset);
    drop(u.key);
  } catch (e) {
    // The reserved place is of no use now. If removing it fails too, the project page offers to remove it.
    if (asset) await studio.removeAsset(asset).catch(() => undefined);
    if (e instanceof DOMException && e.name === "AbortError") drop(u.key);
    else change(u.key, { asset: undefined, percent: 0, error: e instanceof Error && e.constructor === Error ? e.message : messageOf(e) });
  } finally {
    running.delete(u.key);
  }
}

export function upload(project: string, file: File): Promise<void> {
  const u: Upload = { key: crypto.randomUUID(), project, file, percent: 0 };
  useUploads.setState((s) => ({ items: [...s.items, u] }));
  return run(u);
}
export function retry(u: Upload): Promise<void> {
  change(u.key, { error: undefined, percent: 0 });
  return run(u);
}
export function cancel(key: string) {
  const x = running.get(key);
  if (x) x.abort();
  else drop(key);
}

// Leaving the site ends an upload, so ask first.
addEventListener("beforeunload", (e) => {
  if (running.size) e.preventDefault();
});
