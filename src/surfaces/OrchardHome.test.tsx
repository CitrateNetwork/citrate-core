import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { bridge } from "../bridge";
import * as downloads from "../fl/download";
import * as flags from "../shell/flags";
import * as net from "../shell/netScope";
import { pictureKey } from "../shell/orchardPreferences";
import { clearSignOutKeys, resetMemberSlices } from "../shell/session/sensitiveData";
import { freshState, type AppState } from "../shell/state";
import type { Store } from "../shell/store";
import { OrchardHome } from "./OrchardHome";
import { HOME_STORAGE_KEY, bookmark, newHome, publicHtml, resetHome, saveHome, selectPublic, validHome, webLink } from "./orchardHomeData";
import * as media from "./orchardHomeMedia";
import { rasterFits, timelinePhoto, validPhoto } from "./orchardHomeMedia";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const addr = (n:number) => "0x" + n.toString(16).padStart(40,"0");
let host: HTMLDivElement;
let root: Root;
let s: AppState;
let store: Store;
const owner = () => pictureKey(s.authSub,["account"])!;
const read = () => JSON.parse(localStorage.getItem(HOME_STORAGE_KEY)!).pages[owner()];
const render = async () => act(async()=>{root.render(<OrchardHome store={store} s={s}/>);});
const button = (name:string) => {
  const hit = [...host.querySelectorAll("button")].find(b=>b.getAttribute("aria-label")===name || b.textContent?.trim()===name);
  if (!hit) throw Error("Missing button "+name);
  return hit;
};
async function click(name:string) { await act(async()=>button(name).click()); }
async function fill(selector:string, value:string) {
  const el=host.querySelector<HTMLInputElement|HTMLTextAreaElement>(selector)!;
  const proto=el instanceof HTMLInputElement ? HTMLInputElement.prototype : HTMLTextAreaElement.prototype;
  await act(async()=>{
    Object.getOwnPropertyDescriptor(proto,"value")!.set!.call(el,value);
    el.dispatchEvent(new Event("input",{bubbles:true}));
  });
}
function desktop() {
  vi.spyOn(bridge,"mode","get").mockReturnValue("tauri" as never);
  const groups=vi.spyOn(bridge.groups,"list").mockResolvedValue([]);
  const search=vi.spyOn(bridge.social,"directorySearch").mockResolvedValue([]);
  return {groups,search};
}

beforeEach(()=>{
  vi.spyOn(flags,"flag").mockImplementation(id=>id==="ORCHARD_UI"||id==="CONNECTIONS_V2");
  vi.spyOn(downloads,"downloadText").mockResolvedValue("requested");
  host=document.createElement("div");
  document.body.append(host);
  root=createRoot(host);
  s={...freshState("p1"),signedIn:true,authSub:"signed-in-subject",authName:"private account",authInitials:"P"};
  store={state:s,go:vi.fn(),openExternal:vi.fn(),copy:vi.fn()} as unknown as Store;
  localStorage.clear();
});
afterEach(()=>{
  act(()=>root.unmount());
  host.remove();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  resetHome();
  localStorage.clear();
});

describe("Orchard personal home",()=>{
  it("requires a signed-in account and never surfaces another subject or network's entry",async()=>{
    s.signedIn=false;
    await render();
    expect(host.textContent).toContain("Sign in to personalize");
    expect(host.querySelector("textarea")).toBeNull();
    await click("Open account");
    expect(store.go).toHaveBeenCalledWith("settings/account");
    s.signedIn=true;
    await render();
    await fill("textarea","private draft");
    await click("Save entry");
    expect(read().notes[0].text).toBe("private draft");
    expect(localStorage.getItem(HOME_STORAGE_KEY)).not.toContain(s.authSub);
    s.authSub="other-subject";
    await render();
    expect(host.textContent).not.toContain("private draft");
    s.authSub="signed-in-subject";
    const network=vi.spyOn(net,"currentNetKey").mockReturnValue("other-genesis");
    await render();
    expect(host.textContent).not.toContain("private draft");
    await fill("textarea","second network note");
    await click("Save entry");
    expect(read().notes[0].text).toBe("second network note");
    network.mockRestore();
    await render();
    expect(host.textContent).toContain("private draft");
    expect(host.textContent).not.toContain("second network note");
    act(()=>{resetMemberSlices();clearSignOutKeys();});
    expect(localStorage.getItem(HOME_STORAGE_KEY)).toBeNull();
    expect(host.textContent).not.toContain("private draft");
  });
  it("keeps an unsaved entry across local panels, outside storage and outside public selections",async()=>{
    await render();
    await fill("textarea","uncommitted");
    await click("Edit profile");
    await click("Cancel");
    await click("Export public page");
    expect(button("Review selected items").disabled).toBe(true);
    expect(localStorage.getItem(HOME_STORAGE_KEY)).toBeNull();
    await click("Keep private");
    expect(host.querySelector("textarea")!.value).toBe("uncommitted");
    s.authSub="another-account";
    await render();
    expect(host.querySelector("textarea")!.value).toBe("");
  });
  it("removes an open review and invalidates late directory replies on sign-out",async()=>{
    const {search}=desktop();
    saveHome(owner(),{...newHome(),name:"No longer signed in"});
    await render();
    await click("Export public page");
    act(()=>host.querySelector<HTMLInputElement>("input[type=checkbox]")!.click());
    await click("Review selected items");
    const download=button("Download HTML");
    act(()=>{resetMemberSlices();clearSignOutKeys();});
    expect(host.textContent).not.toContain("No longer signed in");
    act(()=>download.click());
    expect(downloads.downloadText).not.toHaveBeenCalled();
    await render();
    await click("Find people →");
    let finish!:(value:{handle:string;address:string}[])=>void;
    search.mockImplementationOnce(()=>new Promise(resolve=>{finish=resolve;}));
    await fill('input[placeholder="@handle"]',"late");
    await click("Search directory");
    act(()=>{resetMemberSlices();clearSignOutKeys();});
    await act(async()=>finish([{handle:"late_person",address:addr(1)}]));
    expect(host.textContent).not.toContain("late_person");
    expect(localStorage.getItem(HOME_STORAGE_KEY)).toBeNull();
  });
  it("validates and edits links locally, opens only on click and confirms private deletion",async()=>{
    await render();
    await click("Edit profile");
    await fill('input[placeholder="Choose a display name"]',"My orchard");
    await fill("textarea","New bio");
    await click("Choose cover 4");
    await click("+ Add link");
    await fill(".oh-link-editor input","Portfolio");
    await fill("input[type=url]","javascript:void(0)");
    await click("Save profile");
    expect(host.querySelector('[role="alert"]')?.textContent).toContain("HTTPS");
    await fill("input[type=url]","https://example.org");
    await click("Save profile");
    expect(read()).toMatchObject({name:"My orchard",bio:"New bio",cover:4,links:[{label:"Portfolio",url:"https://example.org/"}]});
    expect(store.openExternal).not.toHaveBeenCalled();
    act(()=>host.querySelector<HTMLButtonElement>("button.oh-link")!.click());
    expect(store.openExternal).toHaveBeenCalledWith("https://example.org/");
    await fill("textarea","My entry");
    await click("Save entry");
    await click("Delete entry");
    await click("Keep");
    expect(read().notes).toHaveLength(1);
    await click("Delete entry");
    await click("Delete permanently");
    expect(read().notes).toEqual([]);
    expect(downloads.downloadText).not.toHaveBeenCalled();
  });
  it("keeps a draft photo and its description when replacement fails", async()=>{
    const encode=vi.spyOn(media,"timelinePhoto").mockResolvedValue(jpeg);
    await render();
    await fill("textarea","A morning walk");
    async function attach() {
      const input=host.querySelector<HTMLInputElement>('.oh-file input[type="file"]')!;
      Object.defineProperty(input,"files",{value:[new File(["image"],"image.jpg")],configurable:true});
      await act(async()=>{input.dispatchEvent(new Event("change",{bubbles:true}));});
    }
    await attach();
    await fill(".oh-attachment input","The old grove");
    await attach();
    expect(host.querySelector<HTMLInputElement>(".oh-attachment input")?.value).toBe("");
    await fill(".oh-attachment input","A new grove");
    encode.mockRejectedValueOnce(new Error("decode failed"));
    await attach();
    expect(host.querySelector('[role="alert"]')?.textContent).toContain("Choose a PNG");
    expect(host.querySelector(".oh-attachment img")?.getAttribute("src")).toBe(jpeg);
    expect(host.querySelector<HTMLInputElement>(".oh-attachment input")?.value).toBe("A new grove");
    await click("Save entry");
    expect(read().notes[0]).toMatchObject({photo:jpeg,alt:"A new grove",text:"A morning walk"});
  });

  it("keeps the last saved page and preserves the new draft for retry after quota failure",async()=>{
    await render();
    await fill("textarea","Before");
    await click("Save entry");
    const saved=localStorage.getItem(HOME_STORAGE_KEY);
    const write=vi.spyOn(Storage.prototype,"setItem").mockImplementation(()=>{throw Error("quota")});
    await fill("textarea","After");
    await click("Save entry");
    expect(host.textContent).toContain("Local storage is full or blocked");
    expect(host.querySelector("textarea")?.value).toBe("After");
    expect(localStorage.getItem(HOME_STORAGE_KEY)).toBe(saved);
    expect(read().notes.map((note: {text:string})=>note.text)).toEqual(["Before"]);
    write.mockRestore();
    await click("Save entry");
    expect(read().notes.map((note: {text:string})=>note.text)).toEqual(["After","Before"]);
  });
  it("does not report a deletion or clear the confirmation until the change is durable",async()=>{
    await render();
    await fill("textarea","Keep until saved");
    await click("Save entry");
    await click("Delete entry");
    const write=vi.spyOn(Storage.prototype,"setItem").mockImplementation(()=>{throw Error("blocked")});
    await click("Delete permanently");
    expect(host.textContent).toContain("Nothing changed on disk");
    expect(host.textContent).toContain("Keep until saved");
    expect(read().notes).toHaveLength(1);
    write.mockRestore();
    await click("Delete permanently");
    expect(read().notes).toEqual([]);
    expect(host.textContent).not.toContain("Keep until saved");
  });
  it("restores the last committed profile and other accounts after a failed edit",async()=>{
    const first=owner();
    const second=pictureKey("different-account",["account"])!;
    const original={...newHome(),name:"My page",bio:"Saved text",links:[{label:"Home",url:"https://example.org/"}]};
    expect(saveHome(first,original)).toBe("saved");
    expect(saveHome(second,{...newHome(),name:"Separate"})).toBe("saved");
    const write=vi.spyOn(Storage.prototype,"setItem").mockImplementation(()=>{throw Error("quota")});
    expect(saveHome(first,{...original,bio:"Replacement"})).toBe("failed");
    write.mockRestore();
    // A fresh registry repeats startup hydration from Web Storage, without the in-memory slice.
    vi.resetModules();
    const { registerSlice }=await import("../shell/slices/registry");
    const { createSlice }=await import("../shell/slices/createSlice");
    const loaded=registerSlice({id:"l3.orchardHome",lane:"L3",slice:createSlice({pages:{}}),
      persist:{scope:"device",keys:["pages"],storageKey:HOME_STORAGE_KEY}});
    expect(loaded.get().pages).toEqual({[first]:original,[second]:{...newHome(),name:"Separate"}});
  });
  it("requires opt-in and review, escapes page text, and omits the account and other fields",async()=>{
    const {groups,search}=desktop();
    const name='<script>alert("X")</script>';
    saveHome(owner(),{...newHome(),name,bio:"Unselected bio",notes:[{at:1,text:"private note"}]});
    await render();
    await click("Export public page");
    expect(button("Review selected items").disabled).toBe(true);
    expect(host.querySelector("input:checked")).toBeNull();
    act(()=>host.querySelector<HTMLInputElement>("input[type=checkbox]")!.click());
    await click("Review selected items");
    expect(host.textContent).toContain(name);
    expect(host.textContent).not.toContain("private note");
    expect(downloads.downloadText).not.toHaveBeenCalled();
    await click("Download HTML");
    const [file,html,mime]=vi.mocked(downloads.downloadText).mock.calls[0];
    expect(file).toBe("orchard-page.html");
    expect(mime).toBe("text/html;charset=utf-8");
    const doc=new DOMParser().parseFromString(html,"text/html");
    expect(doc.querySelector("h1")?.textContent).toBe(name);
    expect(doc.querySelector("script,link,img,iframe,form,object")).toBeNull();
    expect(doc.querySelector("meta[http-equiv]")?.getAttribute("content")).toContain("default-src 'none'");
    expect(html).not.toMatch(/private account|private note|Unselected bio|signed-in-subject/);
    expect(groups).not.toHaveBeenCalled();
    expect(search).not.toHaveBeenCalled();
  });
  it("uses shared rosters only, deduplicates, enforces eight, reorders and drops stale identities",async()=>{
    const {groups,search}=desktop();
    groups.mockResolvedValue([{id:"first",name:"Private group"},{id:"second",name:"Other group"}] as never);
    vi.spyOn(bridge.groups,"selfAddress").mockResolvedValue(addr(0));
    const roster=vi.spyOn(bridge.groups,"roster").mockResolvedValue(Array.from({length:11},(_,i)=>
      ({address:addr(i),role:i===10?"agent":"member"})) as never);
    vi.spyOn(bridge.social,"resolve").mockResolvedValue([{address:addr(1),handle:"team_mate",network:"discord"}] as never);
    await render();
    expect(groups).not.toHaveBeenCalled();
    await click("Find people →");
    expect(host.querySelectorAll('button[aria-label^="Pin "]')).toHaveLength(9);
    for(let i=0;i<8;i++) act(()=>host.querySelector<HTMLButtonElement>('button[aria-label^="Pin "]')!.click());
    expect(host.querySelector<HTMLButtonElement>('button[aria-label^="Pin "]')?.disabled).toBe(true);
    expect(read().favorites).toHaveLength(8);
    expect(read().favorites[0]).toBe(bookmark(owner(),addr(1)));
    expect(localStorage.getItem(HOME_STORAGE_KEY)).not.toMatch(/team_mate|Private group|Other group|0x00000000000000/);
    await click("Move favorite 1 down");
    expect(read().favorites[1]).toBe(bookmark(owner(),addr(1)));
    await click("Remove favorite 1");
    expect(read().favorites).toHaveLength(7);
    roster.mockResolvedValue([]);
    await click("Refresh");
    expect(host.textContent).toContain("Person unavailable");
    expect(host.textContent).not.toContain("team_mate");
    expect(search).not.toHaveBeenCalled();
  });
  it("only searches a valid, explicitly submitted handle, ignores stale replies and cannot import contacts",async()=>{
    const {search}=desktop();
    let complete!:(value:{handle:string;address:string}[])=>void;
    search.mockImplementationOnce(()=>new Promise(resolve=>{complete=resolve;}));
    await render();
    await click("Find people →");
    const field='input[placeholder="@handle"]';
    await fill(field,"bad handle");
    await click("Search directory");
    expect(search).not.toHaveBeenCalled();
    await fill(field,"@orch");
    expect(search).not.toHaveBeenCalled();
    await click("Search directory");
    expect(search).toHaveBeenCalledWith("x","orch");
    await click("Discord");
    await act(async()=>complete([{handle:"orchard",address:addr(1)}]));
    expect(host.textContent).not.toContain("@orchard");
    search.mockResolvedValueOnce([{handle:"orchid",address:addr(1)},{handle:"wrong",address:addr(2)},{handle:"orch",address:"bad"}]);
    await fill(field,"orc");
    await click("Search directory");
    expect(search).toHaveBeenCalledWith("discord","orc");
    expect(host.textContent).toContain("@orchid");
    expect(host.textContent).not.toContain("@wrong");
    expect(host.querySelector('[aria-label^="Pin "]')).toBeNull();
    await click("Copy handle");
    expect(store.copy).toHaveBeenCalledWith("@orchid","Handle copied");
    await click("LinkedIn");
    expect(host.querySelector(field)).toBeNull();
    expect(host.textContent).toContain("people search is unavailable");
    expect(search).toHaveBeenCalledTimes(2);
    expect(localStorage.getItem(HOME_STORAGE_KEY)).toBeNull();
  });
});

// Bounded frame fixtures exercise dimension checks. Chromium supplies the decoded
// bitmap in production, here the test spies stand at that browser boundary only.
const frame = Uint8Array.from([255,216,255,192,0,11,8,0,1,0,1,1,1,17,0,255,217]);
const jpeg = "data:image/jpeg;base64,"+btoa(String.fromCharCode(...frame));

describe("Orchard media and public copy boundary",()=>{
  it("rejects credential-bearing, non-public, non-HTTPS and malformed destinations",()=>{
    for (const url of ["http://example.org","file:///etc/hosts","https://local","https://a.localhost",
      "https://x:a@example.org","https://127.0.0.1","https://[::1]","https://example.org:444",
      "https://example.org/#draft","https://example.org/?q=private","https://example.org/\u202eread",
      "https://example.org\\@other.example.org","https://x.local","https://xn--abc.com","javascript:void(0)"]) {
      expect(webLink(url),url).toBeNull();
    }
    expect(webLink("  https://Example.org/posts/1  ")).toBe("https://example.org/posts/1");
    expect(validHome({...newHome(),links:[{label:"bad",url:"data:text/html,unsafe"}]})).toBe(false);
    expect(validHome({...newHome(),favorites:[addr(1)]})).toBe(false);
    expect(validHome({...newHome(),cover:"../bad"})).toBe(false);
  });
  it("never emits contacts, photos without their selected entry, or unselected image descriptions",()=>{
    const alt='Private alt " onload="alert(1)';
    const page={...newHome(),favorites:[bookmark(owner(),addr(9))],
      links:[{label:"Project",url:"https://example.org/"},{label:"Private link",url:"https://example.net/"}],
      notes:[{at:1,text:"A bright morning",photo:jpeg,alt}]};
    expect(validHome(page)).toBe(true);
    expect(selectPublic(page,new Set(["photo0"])).notes).toHaveLength(0);
    const textOnly=publicHtml(selectPublic(page,new Set(["note0","link0"])));
    expect(textOnly).toContain("A bright morning");
    expect(textOnly).not.toMatch(/data:image|Private alt|Private link|example.net/);
    expect(textOnly).not.toContain(page.favorites[0]);
    const withImage=publicHtml(selectPublic(page,new Set(["note0","photo0","link0"])));
    const doc=new DOMParser().parseFromString(withImage,"text/html");
    expect(doc.querySelector("img")?.getAttribute("alt")).toBe(alt);
    expect(doc.querySelector("img")?.getAttribute("src")).toBe(jpeg);
    expect(doc.querySelector("img")?.hasAttribute("onload")).toBe(false);
    expect(doc.querySelector("a")?.getAttribute("rel")).toContain("noreferrer");
  });
  it("requires fresh image consent after deselecting a timeline entry",async()=>{
    saveHome(owner(),{...newHome(),notes:[{at:1,text:"One note",photo:jpeg,alt:"Image description"}]});
    await render();
    await click("Export public page");
    const choices=()=>host.querySelectorAll<HTMLInputElement>('input[type="checkbox"]');
    expect(choices()).toHaveLength(1);
    act(()=>choices()[0].click());
    act(()=>choices()[1].click());
    act(()=>choices()[0].click());
    act(()=>choices()[0].click());
    expect(choices()[1].checked).toBe(false);
    await click("Review selected items");
    expect(host.querySelector(".oh-review img")).toBeNull();
    await click("Cancel");
    expect(downloads.downloadText).not.toHaveBeenCalled();
  });
  it("rejects invalid images before decoding and closes the bitmap after producing a bounded JPEG",async()=>{
    const close=vi.fn();
    const decode=vi.fn(async()=>({width:2048,height:1024,close}));
    vi.stubGlobal("createImageBitmap",decode);
    const file=(bytes:Uint8Array,type="image/jpeg")=>({size:bytes.length,type,arrayBuffer:async()=>bytes.buffer}) as File;
    const oversized=frame.slice();
    oversized[7]=17;
    expect(rasterFits(oversized,"image/jpeg")).toBe(false);
    expect(validPhoto("data:image/svg+xml;base64,PHN2Zy8+")).toBe(false);
    expect(validPhoto(jpeg+'" onerror="alert(1)')).toBe(false);
    for (const input of [file(oversized),file(frame,"image/png"),file(new Uint8Array(1_048_577)),file(new Uint8Array(2)),file(new TextEncoder().encode("<svg/>"),"image/svg+xml")]) {
      await expect(timelinePhoto(input)).rejects.toThrow();
    }
    expect(decode).not.toHaveBeenCalled();
    const drawImage=vi.fn();
    vi.spyOn(HTMLCanvasElement.prototype,"getContext").mockReturnValue({fillRect:vi.fn(),drawImage} as never);
    vi.spyOn(HTMLCanvasElement.prototype,"toDataURL").mockReturnValue(jpeg);
    await expect(timelinePhoto(file(frame))).resolves.toBe(jpeg);
    expect(drawImage).toHaveBeenCalledWith(expect.anything(),0,0,960,480);
    expect(close).toHaveBeenCalledOnce();
  });
});
