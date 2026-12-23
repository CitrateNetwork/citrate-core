// ORCHARD-068 / 3. The desktop is the only editor. Discovery reads the same native group
// rosters and opt-in handle directory as Members. No write, credential or signing bridge here.
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { bridge } from "../bridge";
import type { DirectorySearchHit } from "../bridge/domains";
import { OrchardPicture, PicturePicker } from "../components/OrchardPicture";
import { flag } from "../shell/flags";
import { pictureKey, pictureSession, type PictureKey } from "../shell/orchardPreferences";
import { downloadText } from "../fl/download";
import type { SurfaceProps } from "./shared";
import { buildPeopleDirectory, filterPeople, type Person } from "./peopleDirectory";
import {
  bookmark, covers, dateLabel, LINK_LIMIT, NOTE_LIMIT, PHOTO_LIMIT, publicHtml,
  saveHome, selectPublic, useHome, webLink, type Home, type HomeLink, type PublicPage,
} from "./orchardHomeData";
import { timelinePhoto } from "./orchardHomeMedia";
import "./orchardHome.css";

type Panel = "home" | "edit" | "people" | "share";
type OwnerProps = SurfaceProps & { owner: PictureKey };
type ActionProps = { children: ReactNode; onClick: () => void; disabled?: boolean; label?: string; tone?: "solid" | "text" | "remove" };

function Action({children, onClick, disabled, label, tone}: ActionProps) {
  return <button type="button" className={"oh-button " + (tone ?? "")} onClick={onClick}
    disabled={disabled} aria-label={label} title={label}>{children}</button>;
}

const art = (scene: number) => "/orchard/scenes/" + scene + ".svg";
const addresses = /^0x[0-9a-f]{40}$/i;
const short = (address: string) => address.slice(0, 7) + "…" + address.slice(-5);
const handle = /^[a-zA-Z0-9_.]{1,64}$/;
const titleOf = (person: Person) => person.face ? "@" + person.face.handle : short(person.address);

function move<T>(list: T[], index: number, offset: 1 | -1): T[] {
  const copy = list.slice();
  copy.splice(index + offset, 0, ...copy.splice(index, 1));
  return copy;
}

function Sort({index, count, name, onMove, onRemove}: {
  index: number; count: number; name: string; onMove: (offset: -1 | 1) => void; onRemove: () => void;
}) {
  return <div className="oh-sort">
    <Action onClick={()=>onMove(-1)} label={"Move " + name + " up"} disabled={index===0}>↑</Action>
    <Action onClick={()=>onMove(1)} label={"Move " + name + " down"} disabled={index===count-1}>↓</Action>
    <Action tone="remove" onClick={onRemove} label={"Remove " + name}>Remove</Action>
  </div>;
}

function Editor({page, owner, onSave, cancel}: {
  page: Home; owner: PictureKey; onSave: (next: Home) => void; cancel: () => void;
}) {
  const [draft,set] = useState(page);
  const [issue,error] = useState("");
  const updateLink = (index: number, patch: Partial<HomeLink>) =>
    set({...draft,links:draft.links.map((link,i)=>i===index?{...link,...patch}:link)});
  function apply() {
    const links = draft.links.map(link => ({label:link.label.trim(),url:webLink(link.url) ?? ""}));
    if (links.some(l=>!l.label || !l.url)) return error("Give each link a title and a public HTTPS address without credentials, queries or fragments.");
    if (new Set(links.map(l=>l.url)).size !== links.length) return error("Each destination can appear once.");
    onSave({...draft,name:draft.name.trim(),bio:draft.bio.trim(),links});
  }
  return <div className="oh-editor">
    <section className="oh-card">
      <h2>About me</h2>
      <p>This name belongs to your page. It won’t change your account.</p>
      <label>Page name<input maxLength={48} value={draft.name} placeholder="Choose a display name" onChange={e=>set({...draft,name:e.target.value})}/></label>
      <label>Bio<textarea value={draft.bio} maxLength={280} rows={4} placeholder="What are you working on?" onChange={e=>set({...draft,bio:e.target.value})}/></label>
      <small>{draft.bio.length} / 280</small>
      <h3>Cover illustration</h3>
      <div className="oh-covers">
        {covers.map((name,i)=><button type="button" key={name} aria-label={"Choose cover "+(i+1)}
          aria-pressed={draft.cover===i+1} onClick={()=>set({...draft,cover:i+1})}><img src={art(i+1)} alt=""/></button>)}
      </div>
      <PicturePicker scope={owner} label="Change my account picture"/>
    </section>
    <section className="oh-card">
      <div className="oh-heading"><h2>My links</h2><small>{draft.links.length} / {LINK_LIMIT}</small></div>
      <p>Use a direct HTTPS address. Remove tracking parameters and private information.</p>
      {draft.links.map((link,i)=><div className="oh-link-editor" key={i}>
        <label>Link {i+1} title<input value={link.label} maxLength={50} onChange={e=>updateLink(i,{label:e.target.value})}/></label>
        <label>Web address {i+1}<input value={link.url} maxLength={1024} type="url" placeholder="https://" onChange={e=>updateLink(i,{url:e.target.value})}/></label>
        <Sort index={i} count={draft.links.length} name={"link "+(i+1)} onRemove={()=>set({...draft,links:draft.links.filter((_,j)=>i!==j)})}
          onMove={offset=>set({...draft,links:move(draft.links,i,offset)})}/>
      </div>)}
      <Action disabled={draft.links.length>=LINK_LIMIT} onClick={()=>set({...draft,links:[...draft.links,{label:"",url:""}]})}>+ Add link</Action>
    </section>
    <div className="oh-controls">{issue && <span role="alert">{issue}</span>}
      <Action onClick={cancel}>Cancel</Action><Action tone="solid" onClick={apply}>Save profile</Action></div>
  </div>;
}

type EntryDraft = {text:string;photo:string;alt:string};
function Timeline({page,save,draft}: {page:Home; save:(next:Home)=>boolean; draft:{current:EntryDraft}}) {
  const [text,setText] = useState(draft.current.text);
  const [photo,setPhoto] = useState(draft.current.photo);
  const [alt,setAlt] = useState(draft.current.alt);
  // Keep a draft through the local panels without putting it into storage or the export candidate.
  useEffect(()=>{draft.current={text,photo,alt};},[text,photo,alt,draft]);
  const [busy,loading] = useState(false);
  const [issue,error] = useState("");
  const [removing,remove] = useState<number|null>(null);
  const request = useRef(0);
  useEffect(()=>()=>{request.current++;},[]);
  async function attach(file: File) {
    const id = ++request.current, session = pictureSession();
    loading(true); error("");
    const live = () => id===request.current && session===pictureSession();
    try {
      const data = await timelinePhoto(file);
      if (live()) { setPhoto(data); setAlt(""); }
    } catch {
      if (live()) error("Choose a PNG, JPEG or WebP up to 1 MB and 4,096 pixels per side.");
    } finally { if (live()) loading(false); }
  }
  function post() {
    if (!text.trim() || (photo && !alt.trim()) || busy) return;
    const note = {at:Date.now(),text:text.trim(),...(photo?{photo,alt:alt.trim()}:{})};
    if (!save({...page,notes:[note,...page.notes]})) return;
    setText(""); setPhoto(""); setAlt(""); error(""); remove(null);
  }
  const photoRoom = page.notes.filter(n=>n.photo).length < PHOTO_LIMIT;
  return <section aria-label="Private timeline" className="oh-stack">
    <section className="oh-card">
      <div className="oh-heading"><h2>My timeline</h2><span className="oh-chip">Only me</span></div>
      {page.notes.length===NOTE_LIMIT ? <p>You have {NOTE_LIMIT} entries. Remove an entry to make room.</p> :
      <>
        <textarea aria-label="New private entry" placeholder="What would you like to remember?" rows={3} maxLength={600}
          value={text} onChange={e=>setText(e.target.value)}/>
        {photo && <div className="oh-attachment">
          <img src={photo} alt="Selected image preview"/>
          <label>Image description<input value={alt} maxLength={140} onChange={e=>setAlt(e.target.value)}/></label>
          <Action disabled={busy} onClick={()=>{setPhoto("");setAlt("");error("");}} tone="remove">Remove image</Action>
        </div>}
        <div className="oh-heading">
          {photoRoom ? <label className="oh-file">{busy?"Reading image…":photo?"Replace image":"+ Add image"}
            <input type="file" accept="image/png,image/jpeg,image/webp" disabled={busy} onChange={e=>{
              const f=e.currentTarget.files?.[0]; e.currentTarget.value=""; if (f) void attach(f);
            }}/></label> : <small>Four images saved. Remove one to add another.</small>}
          <small>{text.length} / 600</small>
          <Action tone="solid" onClick={post} disabled={!text.trim() || !!(photo && !alt.trim()) || busy}>Save entry</Action>
        </div>
        {issue && <p role="alert">{issue}</p>}
      </>}
      {!page.notes.length && <p className="oh-help">Save a copy before signing out. Only entries you select can appear in an exported page.</p>}
    </section>
    {page.notes.map((note,i)=><article className="oh-card" key={note.at+"-"+i}>
      <div className="oh-heading"><time dateTime={new Date(note.at).toISOString()}>{dateLabel(note.at)}</time>
        <Action tone="text" onClick={()=>remove(i)}>Delete entry</Action></div>
      <p className="oh-body">{note.text}</p>
      {note.photo && <img className="oh-media" src={note.photo} alt={note.alt}/>}
      {removing===i && <div className="oh-controls"><span>Delete this entry from this device?</span>
        <Action onClick={()=>remove(null)}>Keep</Action>
        <Action tone="remove" onClick={()=>{if(save({...page,notes:page.notes.filter((_,j)=>i!==j)})) remove(null);}}>Delete permanently</Action></div>}
    </article>)}
  </section>;
}

// Identity's opt-in directory supports X and Discord only. It returns published wallet
// bindings. These must never be interpreted as comms addresses, friends or group membership.
function Directory({store}: Pick<SurfaceProps,"store">) {
  const [source,choose] = useState<"x"|"discord"|"linkedin">("x");
  const [query,type] = useState("");
  const [hits,show] = useState<DirectorySearchHit[]>([]);
  const [note,say] = useState("");
  const [loading,setLoading] = useState(false);
  const request = useRef(0);
  function clear() { request.current++; show([]); say(""); setLoading(false); }
  useEffect(()=>()=>{request.current++;},[]);
  async function search() {
    clear();
    const q=query.trim().replace(/^@/,"");
    if (source==="linkedin" || bridge.mode!=="tauri") return;
    if (!handle.test(q)) return say("Enter a handle using letters, numbers, dots or underscores.");
    const id=request.current, session=pictureSession();
    const live=()=>id===request.current && session===pictureSession();
    setLoading(true);
    try {
      const results = await bridge.social.directorySearch(source,q);
      if (!live()) return;
      const valid = results.filter(hit=>handle.test(hit.handle) && addresses.test(hit.address) &&
        hit.handle.toLowerCase().startsWith(q.toLowerCase())).slice(0,20);
      show(valid);
      if (!valid.length) say("No published matches returned. You can still invite someone directly from Groups.");
    } catch { if(live()) say("The Citrate directory is unavailable. Try again later."); }
    finally { if(live()) setLoading(false); }
  }
  return <section className="oh-card">
    <h2>Find by handle</h2>
    <p>Search handles people chose to list in Citrate. Your query goes to Citrate Identity only when you search. No contact lists are imported.</p>
    <div className="oh-controls">{(["x","discord","linkedin"] as const).map((item,i)=>
      <button key={item} type="button" aria-pressed={source===item} className="oh-button" onClick={()=>{clear();choose(item);type("");}}>
        {["X","Discord","LinkedIn"][i]}</button>)}</div>
    {source==="linkedin" ? <p>{flag("CONNECTIONS_V2")?"LinkedIn can verify your own profile in Connections.":"LinkedIn verification is unavailable in this build."} LinkedIn people search is unavailable.</p> :
      bridge.mode!=="tauri" ? <p>Directory search requires the desktop app.</p> :
      <form onSubmit={e=>{e.preventDefault();void search()}}>
        <label>Published handle<input maxLength={65} placeholder="@handle" value={query} onChange={e=>{clear();type(e.target.value)}}/></label>
        <button className="oh-button solid" type="submit" disabled={!query.trim()||loading}>{loading?"Searching…":"Search directory"}</button>
      </form>}
    <p role="status">{note}</p>
    {hits.map(hit=><div className="oh-person" key={hit.handle+hit.address}><div><strong>@{hit.handle}</strong><small>{hit.address}</small></div>
      <Action onClick={()=>store.copy("@"+hit.handle,"Handle copied")}>Copy handle</Action></div>)}
    <div className="oh-controls"><Action tone="text" onClick={()=>store.go("settings/connections")}>Manage connections ↗</Action>
      <Action tone="text" onClick={()=>store.go("groups/members")}>Group invitations ↗</Action></div>
  </section>;
}

function PublicReview({page,close,active}: {page:Home;close:()=>void;active:()=>boolean}) {
  const [selected,mark]=useState(new Set<string>());
  const [preview,review]=useState<PublicPage|null>(null);
  const [notice,say]=useState("");
  const reviewHeading=useRef<HTMLHeadingElement>(null);
  useEffect(()=>{ if(preview) reviewHeading.current?.focus(); },[preview]);
  function option(key:string,label:ReactNode) {
    return <label className="oh-check"><input type="checkbox" checked={selected.has(key)}
      onChange={e=>{
        const next=new Set(selected);
        if(e.target.checked) next.add(key);
        else {next.delete(key); if(key.startsWith("note")) next.delete(key.replace("note","photo"));}
        mark(next);
      }}/><span>{label}</span></label>;
  }
  async function download() {
    if(!preview || !active()) return;
    try {
      await downloadText("orchard-page.html",publicHtml(preview),"text/html;charset=utf-8");
      say("Download requested. Check your downloads for orchard-page.html. Nothing was published.");
    } catch {say("This window could not start a download. The page stays private.");}
  }
  if (preview) return <div className="oh-review oh-stack">
    <section className="oh-card">
      <div className="oh-heading"><h2 tabIndex={-1} ref={reviewHeading}>Review your public copy</h2><span className="oh-chip">Preview only</span></div>
      <p>Anyone with this HTML file can read and copy the items below. Changes to your home cannot recall an exported copy.</p>
    </section>
    <section className="oh-card oh-public">
      <h2>{preview.name || "Orchard notes"}</h2>
      {preview.bio && <p className="oh-body">{preview.bio}</p>}
      {preview.links.map((link,i)=><div className="oh-link" key={i}><strong>{link.label}</strong><small>{link.url}</small></div>)}
      {preview.notes.map((note,i)=><article key={i}><small>{dateLabel(note.at)}</small><p className="oh-body">{note.text}</p>
        {note.photo && <><img className="oh-media" alt={note.alt} src={note.photo}/><small>Image description · {note.alt}</small></>}</article>)}
    </section>
    <div className="oh-controls"><Action onClick={()=>{review(null);say("")}}>Change selection</Action>
      <Action onClick={close}>Cancel</Action><Action tone="solid" onClick={()=>void download()}>Download HTML</Action></div>
    <p role="status">{notice}</p>
  </div>;
  return <section className="oh-card oh-review">
    <h2>Choose what to share</h2>
    <p>Make a standalone public copy to share yourself. Nothing goes online here. Your account picture, account details and Top 8 stay private.</p>
    {page.name && option("name",<>Page name · {page.name}</>)}
    {page.bio && option("bio",<>Bio · {page.bio}</>)}
    {page.links.map((link,i)=><div key={i}>{option("link"+i,<>{link.label}<small>{link.url}</small></>)}</div>)}
    {page.notes.map((note,i)=><div key={i}>{option("note"+i,<><small>{dateLabel(note.at)}</small>{note.text}</>)}
      {note.photo && selected.has("note"+i) && option("photo"+i,<>Include this image and its description · {note.alt}<img className="oh-thumbnail" src={note.photo} alt={note.alt}/></>)}</div>)}
    {!page.name&&!page.bio&&!page.links.length&&!page.notes.length && <p>Add a bio, link or entry to your home to make a public copy.</p>}
    <div className="oh-controls"><Action onClick={close}>Keep private</Action>
      <Action tone="solid" disabled={!selected.size} onClick={()=>review(selectPublic(page,selected))}>Review selected items</Action></div>
  </section>;
}

function HomeBody({s,store,owner}: OwnerProps) {
  const page=useHome(owner);
  const [panel,show]=useState<Panel>("home");
  const [message,say]=useState("");
  const [contacts,list]=useState<Person[]>([]);
  const [rosterState,status]=useState<"idle"|"loading"|"ready"|"partial"|"unavailable">("idle");
  const [filter,search]=useState("");
  const [limit,more]=useState(24);
  const request=useRef(0);
  const heading=useRef<HTMLHeadingElement>(null);
  const scroller=useRef<HTMLElement>(null);
  const draft=useRef<EntryDraft>({text:"",photo:"",alt:""});
  const session=useRef(pictureSession()).current;
  const active=()=>pictureSession()===session && store.state.signedIn &&
    pictureKey(store.state.authSub,["account"])===owner;

  function change(to: Panel) {
    show(to); say("");
  }
  useEffect(()=>{
    if (scroller.current) scroller.current.scrollTop=0;
    heading.current?.focus({preventScroll:true});
  },[panel]);
  function save(next: Home):boolean {
    if (!active()) return false;
    const result=saveHome(owner,next);
    if(result==="invalid") {say("Check field lengths, links and image limits. Remove hidden control characters.");return false;}
    if(result==="failed") {
      say("Local storage is full or blocked. Nothing changed on disk. Free some space or allow storage, then try again.");
      return false;
    }
    say("Saved on this device.");
    return true;
  }
  // Do not read the global People cache after a session transition. These scoped reads
  // do not consume group messages. Names and resolved handles never enter local storage.
  async function refresh() {
    const id=++request.current;
    const current=()=>id===request.current && active();
    list([]);status("loading");
    if(bridge.mode!=="tauri"){status("unavailable");return;}
    try {
      const groups=await bridge.groups.list();
      if(!current())return;
      if(!groups.length){status("ready");return;}
      const self=await bridge.groups.selfAddress();
      if(!current())return;
      if(!addresses.test(self)) throw Error("unavailable");
      const rosters:Record<string,{address:string;role:string}[]>=Object.create(null);
      const unique=new Set<string>();
      let partial=false;
      for(let i=0;i<groups.length;i+=6) {
        if(!current())return;
        await Promise.all(groups.slice(i,i+6).map(async group=>{
          try {
            const members=await bridge.groups.roster(group.id);
            rosters[group.id]=members.filter(m=>m.role!=="agent" && addresses.test(m.address));
            rosters[group.id].forEach(m=>unique.add(m.address));
          }catch { partial=true; }
        }));
      }
      if(!current())return;
      const faces=unique.size ? await bridge.social.resolve([...unique]).catch(()=>{partial=true;return []}) : [];
      if(!current())return;
      list(buildPeopleDirectory(groups,rosters,faces,self));status(partial?"partial":"ready");
    } catch { if(current()){list([]);status("unavailable");} }
  }
  useEffect(()=>{
    if(page.favorites.length)void refresh();
    return ()=>{request.current++;};
  },[owner]);
  const people=filterPeople(contacts,filter);
  const byBookmark=useMemo(()=>new Map<string,Person>(contacts.map(person=>[bookmark(owner,person.address),person])),[contacts,owner]);
  if (session!==pictureSession()) return null;
  const pins=page.favorites.map(k=>byBookmark.get(k));
  const byline=page.name||s.authName||"My home";
  const manage=()=>{change("people");search("");more(24);void refresh();};
  const toggle=(key:string)=>save({...page,favorites:page.favorites.includes(key)?page.favorites.filter(k=>k!==key):[...page.favorites,key]});
  const portrait=(person: Person)=><span className="oh-monogram" aria-hidden="true">
    <OrchardPicture scope={pictureKey(s.authSub,["member",person.groups[0].id,person.address])} size={38}>
      {(person.face?.handle.slice(0,2)||person.address.slice(2,4)).toUpperCase()}
    </OrchardPicture></span>;
  const board=<section className="oh-card">
    <div className="oh-heading"><h2>Top 8</h2><small>{page.favorites.length} / 8</small></div>
    {!pins.length && <p>Keep the people you work with close. Only you can see this list.</p>}
    {pins.map((person,i)=><div className="oh-person" key={page.favorites[i]}>
      {person?portrait(person):<span className="oh-monogram">{i+1}</span>}
      <div className="oh-grow"><strong>{person?titleOf(person):rosterState==="loading"?"Checking…":"Person unavailable"}</strong>
        <small>{person?person.groups[0].name:"Private bookmark"}</small></div>
      {panel==="people" && <Sort index={i} count={pins.length} name={"favorite "+(i+1)} onRemove={()=>toggle(page.favorites[i])}
        onMove={offset=>save({...page,favorites:move(page.favorites,i,offset)})}/>}
    </div>)}
    {panel!=="people"&&<Action tone="text" onClick={manage}>{pins.length?"Manage Top 8":"Find people"} →</Action>}
  </section>;
  const headingText={home:byline,edit:"Edit my home",people:"People and groups",share:"Public copy"};
  return <section ref={scroller} className="oh-root" aria-label="Personal home">
    <div className="oh-wrap">
      <div className="oh-heading oh-pagehead">
        <div className="oh-kicker">My home <span>·</span> Private on this device</div>
        {panel!=="home"&&<Action tone="text" onClick={()=>change("home")}>← Back to home</Action>}
      </div>
      {panel==="home"&&<div className="oh-banner"><img src={art(page.cover)} alt=""/></div>}
      <div className={"oh-heading "+(panel==="home"?"oh-profile":"oh-title")}>
        {panel==="home"&&<div className="oh-portrait"><OrchardPicture scope={owner} size={88}>{s.authInitials || byline.slice(0,1).toUpperCase()}</OrchardPicture></div>}
        <h1 ref={heading} tabIndex={-1}>{headingText[panel]}</h1>
        {panel==="home"&&<div className="oh-controls"><Action onClick={()=>change("edit")}>Edit profile</Action>
          <Action tone="solid" onClick={()=>change("share")}>Export public page</Action></div>}
      </div>
      {message&&<p className="oh-notice" role="status">{message}</p>}
      {panel==="home"&&<>
        <div className="oh-intro">
          {page.bio?<p className="oh-body">{page.bio}</p>:<Action tone="text" onClick={()=>change("edit")}>+ Add a short bio</Action>}
          <small>This draft is unencrypted on this device. Core tries to clear it at sign-out. Avoid sensitive details on shared devices.</small>
        </div>
        <div className="oh-columns">
          <Timeline page={page} save={save} draft={draft}/>
          <div className="oh-stack">{board}
            <section className="oh-card">
              <div className="oh-heading"><h2>My links</h2><Action tone="text" onClick={()=>change("edit")}>{page.links.length?"Edit":"+ Add"}</Action></div>
              {page.links.length===0&&<p>Collect links to your work, writing and projects.</p>}
              {page.links.map((link,i)=><button type="button" className="oh-link" key={i} title={link.url} onClick={()=>void store.openExternal(link.url)}>
                <span><strong>{link.label}</strong><small>{new URL(link.url).hostname}</small></span><span aria-hidden="true">↗</span>
              </button>)}
            </section>
          </div>
        </div>
      </>}
      {panel==="edit"&&<Editor page={page} owner={owner} cancel={()=>change("home")} onSave={next=>{if(save(next))show("home")}}/>}
      {panel==="people"&&<div className="oh-columns">
        <section className="oh-card">
          <div className="oh-heading"><h2>Shared groups</h2><Action onClick={()=>void refresh()} disabled={rosterState==="loading"}>Refresh</Action></div>
          <p>Choose up to eight people from your current group rosters. Nobody is notified.</p>
          <label>Filter people<input type="search" placeholder="Handle, address or group" value={filter} onChange={e=>{search(e.target.value);more(24)}}/></label>
          <div role="status">{rosterState==="loading"?"Reading your group rosters…":
            rosterState==="unavailable"?"Group rosters are unavailable. Check your desktop connection and refresh.":
            rosterState==="partial"?"Some members or handles could not be checked. Refresh to try again.":
            !people.length?filter?"No matching people.":"No other people found in your groups.":""}</div>
          {people.slice(0,limit).map(person=>{
            const id=bookmark(owner,person.address),saved=page.favorites.includes(id);
            return <div className="oh-person" key={id}>{portrait(person)}
              <div className="oh-grow"><strong>{titleOf(person)}</strong><small>{person.groups.map(g=>g.name).join(" · ")}</small></div>
              <Action disabled={!saved&&pins.length>=8} label={(saved?"Remove ":"Pin ")+titleOf(person)} onClick={()=>toggle(id)}>{saved?"Unpin":"Pin"}</Action>
            </div>;
          })}
          {people.length>limit&&<Action onClick={()=>more(limit+24)}>Show more</Action>}
        </section>
        <div className="oh-stack">{board}<Directory store={store}/></div>
      </div>}
      {panel==="share"&&<PublicReview page={page} active={active} close={()=>change("home")}/>}
    </div>
  </section>;
}

export function OrchardHome({store,s}:SurfaceProps) {
  const owner=pictureKey(s.signedIn?s.authSub:null,["account"]);
  if(!owner) return <section className="oh-root"><div className="oh-wrap oh-card"><h1>My home</h1>
    <p>Sign in to personalize your home on this device.</p><Action onClick={()=>store.go("settings/account")}>Open account</Action></div></section>;
  return <HomeBody key={owner+pictureSession()} owner={owner} s={s} store={store}/>;
}
