// L3 · Personal home. The only persisted input is the person's own local editing.
// An account picture key covers the live subject and genesis. No inferred handle,
// account email, directory result, social graph or group message enters an export.
import { useMemo } from "react";
import { keccak256, toBytes } from "viem";
import { createSlice, type Slice } from "../shell/slices/createSlice";
import { registerSlice } from "../shell/slices/registry";
import type { PictureKey } from "../shell/orchardPreferences";
import { validPhoto } from "./orchardHomeMedia";

export const HOME_STORAGE_KEY = "citrate-core.v60.l3.orchard-home";
export const NOTE_LIMIT = 24;
export const PHOTO_LIMIT = 4;
export const LINK_LIMIT = 8;
export const covers = ["Orchard", "Hills", "Sunset", "Fields", "River", "Grove"];
export interface HomeLink { label: string; url: string }
export interface HomeNote { at: number; text: string; photo?: string; alt?: string }
export interface Home {
  name: string; bio: string; cover: number; links: HomeLink[]; notes: HomeNote[]; favorites: string[];
}
export const newHome = (): Home => ({name:"",bio:"",cover:1,links:[],notes:[],favorites:[]});
export const bookmark = (owner: PictureKey, address: string) =>
  keccak256(toBytes(JSON.stringify([owner, "top8", address.toLowerCase()])));

export function webLink(raw: string): string | null {
  const value = raw.trim();
  // These are public links. No credentials, private hosts, custom ports, query
  // parameters or fragments (often the location of an access token).
  if (value.length > 1024 || !/^https:\/\/[a-z0-9.-]+(?:\/[^\s?#\\]*)?$/i.test(value) ||
      /[\p{Cc}\p{Cf}]/u.test(value)) return null;
  try {
    const u = new URL(value);
    const host = u.hostname;
    if (u.protocol !== "https:" || u.username || u.password ||
        !/^(?:[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,63}$/.test(host) ||
        /\.(local|localhost|internal|lan|home|test|invalid|onion)$/.test(host) ||
        host.split(".").some(label => label.startsWith("xn--")) || u.href.length > 1024) return null;
    return u.href;
  } catch { return null; }
}

function text(x: unknown, max: number, empty = false): x is string {
  return typeof x === "string" && x.length <= max && (empty || !!x.trim()) &&
    !/[\p{Cf}\u0000-\u0009\u000b-\u001f\u007f]/u.test(x);
}
const record = (v: unknown): v is Record<string, unknown> => !!v && typeof v === "object" && !Array.isArray(v);
function safeNote(x: unknown): x is HomeNote {
  return record(x) && typeof x.at === "number" && Number.isSafeInteger(x.at) && x.at > 0 && x.at < 8.64e15 &&
    text(x.text, 600) && (x.photo === undefined ? x.alt === undefined : validPhoto(x.photo) && text(x.alt, 140));
}
export function validHome(v: unknown): v is Home {
  return record(v) && text(v.name, 48, true) && text(v.bio, 280, true) &&
    typeof v.cover === "number" && Number.isInteger(v.cover) && v.cover >= 1 && v.cover <= covers.length &&
    Array.isArray(v.links) && v.links.length <= LINK_LIMIT &&
    v.links.every(l => record(l) && text(l.label, 50) && typeof l.url === "string" && webLink(l.url) === l.url) &&
    Array.isArray(v.notes) && v.notes.length <= NOTE_LIMIT && v.notes.every(safeNote) &&
    v.notes.filter(n => n.photo).length <= PHOTO_LIMIT &&
    Array.isArray(v.favorites) && v.favorites.length <= 8 && new Set(v.favorites).size === v.favorites.length &&
    v.favorites.every(k=>typeof k==="string" && /^0x[a-f0-9]{64}$/.test(k));
}

// Keep distinct subject + genesis pages under a single classified key. Sign-out
// clears every network together, including scopes no longer selected in this build.
type SavedHomes = { pages: Record<string, Home> };
const account = /^account:0x[a-f0-9]{64}$/;
let local: Slice<SavedHomes> | undefined;
function homeSlice() {
  return local ??= registerSlice({
    id:"l3.orchardHome",lane:"L3",slice:createSlice<SavedHomes>({pages:{}}),
    persist:{scope:"device",keys:["pages"],storageKey:HOME_STORAGE_KEY},
  });
}
export function useHome(owner: PictureKey) {
  const value = homeSlice().use().pages?.[owner];
  return useMemo(()=>validHome(value) ? value : newHome(),[value,owner]);
}
export function saveHome(owner: PictureKey, page: Home): "saved" | "memory" | "invalid" {
  if (!account.test(owner) || !validHome(page)) return "invalid";
  const slice = homeSlice();
  const previous = slice.get().pages;
  const pages: SavedHomes["pages"] = {};
  if (record(previous)) {
    for (const [key,value] of Object.entries(previous)) {
      if (key!==owner && account.test(key) && validHome(value)) pages[key]=value;
    }
  }
  pages[owner]=page;
  slice.set({pages});
  try {
    const saved = localStorage.getItem(HOME_STORAGE_KEY);
    if (saved === JSON.stringify({pages})) return "saved";
    // Do not remove another network's saved work on a quota error. If this was the
    // only saved page, prefer no copy over restoring a deletion on the next launch.
    if (saved) {
      const before: unknown = JSON.parse(saved);
      if (record(before) && record(before.pages) && Object.keys(before.pages).length===1 &&
          Object.prototype.hasOwnProperty.call(before.pages,owner)) localStorage.removeItem(HOME_STORAGE_KEY);
    }
  } catch { /* The slice stays available while the app is open. */ }
  return "memory";
}
export function resetHome() { local?.set({pages:{}}); }

export type PublicPage = Pick<Home,"name"|"bio"|"links"|"notes">;
export function selectPublic(page: Home, selected: ReadonlySet<string>): PublicPage {
  // Explicit projection. Adding a new profile field can never expose it by default.
  return {
    name: selected.has("name") ? page.name : "",
    bio: selected.has("bio") ? page.bio : "",
    links: page.links.flatMap(({label,url},i)=>selected.has("link"+i) && webLink(url) ? [{label,url}] : []),
    notes: page.notes.flatMap(({at,text,photo,alt},i)=>selected.has("note"+i) ?
      [{at,text,...(selected.has("photo"+i) && validPhoto(photo) ? {photo,alt} : {})}] : []),
  };
}

const escape = (v: string) => v.replace(/&/g,"&amp;").replace(/</g,"&lt;").replace(/>/g,"&gt;")
  .replace(/"/g,"&quot;").replace(/'/g,"&#39;");
export const dateLabel = (at: number) => new Date(at).toLocaleDateString(undefined, {year:"numeric",month:"short",day:"numeric"});
export function publicHtml(page: PublicPage): string {
  const title = escape(page.name || "Orchard notes");
  const links = page.links.map(l => {
    const url = webLink(l.url);
    return url ? '<a href="'+escape(url)+'" rel="noreferrer noopener">'+escape(l.label)+' <small>'+escape(new URL(url).hostname)+'</small></a>' : "";
  }).join("");
  const notes = page.notes.map(n=>'<article><small>'+escape(dateLabel(n.at))+'</small><p>'+escape(n.text)+'</p>'+
    (validPhoto(n.photo)?'<img alt="'+escape(n.alt || "")+'" src="'+n.photo+'">':"")+'</article>').join("");
  return '<!doctype html><html lang="en"><head><meta charset="utf-8">'+
    '<meta http-equiv="Content-Security-Policy" content="default-src &#39;none&#39;; style-src &#39;unsafe-inline&#39;; img-src data:; base-uri &#39;none&#39;; form-action &#39;none&#39;">'+
    '<meta name="referrer" content="no-referrer"><meta name="viewport" content="width=device-width,initial-scale=1"><title>'+title+'</title>'+
    '<style>body{margin:0;background:#f5f8ef;color:#173d30;font:17px/1.55 system-ui}main{max-width:680px;margin:auto;padding:6vw 24px;overflow-wrap:anywhere}header{border-radius:26px;padding:34px;background:radial-gradient(circle at 90% 15%,#ffe19c 0 28px,transparent 29px),linear-gradient(130deg,#e0f5b6,#a9e0b6)}h1{font-size:clamp(30px,6vw,50px);line-height:1.1;letter-spacing:-.045em;margin:24px 0 10px}p{white-space:pre-wrap}a,article{display:block;margin:16px 0;padding:19px 24px;border-radius:18px;background:white;color:inherit}small{display:block;font-size:13px}img{max-width:100%;border-radius:14px}</style></head>'+
    '<body><main><header><small>Citrate · Orchard</small><h1>'+title+'</h1>'+(page.bio?'<p>'+escape(page.bio)+'</p>':"")+'</header>'+links+notes+'</main></body></html>';
}
