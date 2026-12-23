// Decoration only. The surrounding controls keep their names, roles and trust indicators.
// Data sources: orchardPreferences and the existing local Rust avatar store. No remote URLs.
import { useEffect, useRef, useState, type ReactNode } from "react";
import { checkAvatarFile, MAX_AVATAR_BYTES } from "../agent/agentProfile";
import { bridge } from "../bridge";
import { rasterFits } from "../surfaces/orchardHomeMedia";
import { SCENES, SCENE_NAMES, PEOPLE, pictureKey, pictureSession, presetsFor, setLocalPicture, useLocalPicture, type PictureKey, type Picture } from "../shell/orchardPreferences";

export function checkedRaster(uri: string): string | null {
  if (typeof uri !== "string" || uri.length > 4 * Math.ceil(MAX_AVATAR_BYTES / 3) + 32) return null;
  const match = /^data:image\/(png|jpeg|webp);base64,([A-Za-z0-9+/]+={0,2})$/.exec(uri);
  if (!match) return null;
  try {
    const bytes = Uint8Array.from(atob(match[2]), (c) => c.charCodeAt(0));
    const check = checkAvatarFile(bytes);
    return check.ok && check.type === "image/" + match[1] && rasterFits(bytes, check.type) ? uri : null;
  } catch {
    return null;
  }
}

// Never pass the source file or its name to Core. Decode a size-limited raster and re-encode
// only the pixels as a small PNG. There is no SVG decoder or file path in the upload flow.
async function normalizedPng(file: File): Promise<string> {
  if (!file.size || file.size > MAX_AVATAR_BYTES) throw Error("size");
  const bytes = new Uint8Array(await file.arrayBuffer());
  const check = checkAvatarFile(bytes);
  if (!check.ok || (file.type && file.type !== check.type)) throw Error("type");
  if (!rasterFits(bytes, check.type)) throw Error("dimensions");
  const bitmap = await createImageBitmap(new Blob([bytes], { type: check.type }));
  try {
    const { width, height } = bitmap;
    if (!width || !height || width > 4096 || height > 4096) throw Error("dimensions");
    const canvas = document.createElement("canvas");
    const side = Math.min(width, height);
    const size = Math.min(256, side);
    canvas.width = canvas.height = size;
    const ctx = canvas.getContext("2d");
    if (!ctx) throw Error("canvas");
    ctx.drawImage(bitmap, (width - side) / 2, (height - side) / 2, side, side, 0, 0, size, size);
    const uri = checkedRaster(canvas.toDataURL("image/png"));
    if (!uri?.startsWith("data:image/png;base64,")) throw Error("encode");
    return uri.slice(uri.indexOf(",") + 1);
  } finally {
    bitmap.close();
  }
}

type Props = { scope: PictureKey | null; size: number; children?: ReactNode };
function LocalImage({ value, size, children }: Omit<Props, "scope"> & { value: Picture }) {
  const [failed, setFailed] = useState(false);
  const [raster, setRaster] = useState<string | null>(null);
  useEffect(() => {
    if (!value.startsWith("file:")) return;
    let live = true;
    void Promise.resolve().then(() => bridge.acp.avatarRead(value.slice(5))).then(
      (uri) => { if (live) setRaster(checkedRaster(uri)); },
      () => { if (live) setFailed(true); },
    );
    return () => { live = false; };
  }, [value]);
  const folder = (PEOPLE as readonly string[]).includes(value) ? "people" :
    (SCENES as readonly string[]).includes(value) ? "scenes" : "fruit";
  const src = value.startsWith("file:") ? raster : "/orchard/" + folder + "/" + value + ".svg";
  if (failed || !src) return <>{children}</>;
  return <img src={src} alt="" aria-hidden="true" width={size} height={size} onError={() => setFailed(true)}
    style={{ display: "inline-block", verticalAlign: "middle", borderRadius: "50%", objectFit: "cover", flexShrink: 0 }} />;
}

function Chosen({ scope, size, children }: Props & { scope: PictureKey }) {
  const value = useLocalPicture(scope);
  // Remount before the next image resolves, so stale reads cannot paint a different account.
  return value ? <LocalImage key={scope + value} value={value} size={size}>{children}</LocalImage> : <>{children}</>;
}

export function OrchardPicture({ scope, ...rest }: Props) {
  return scope ? <Chosen scope={scope} {...rest} /> : <>{rest.children}</>;
}

function presetName(value: string) {
  return SCENE_NAMES[(SCENES as readonly string[]).indexOf(value)] ?? value;
}

function Choices({ scope, label }: { scope: PictureKey; label: string }) {
  const selected = useLocalPicture(scope);
  const request = useRef(0);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState("");
  useEffect(() => () => { request.current++; }, []);
  function choose(value: Picture | null) {
    request.current++;
    setBusy(false);
    setNotice(setLocalPicture(scope, value) ? "" : "Could not save your choice on this device. Try again.");
  }
  async function upload(file: File) {
    const job = ++request.current;
    const session = pictureSession();
    const current = () => request.current === job && pictureSession() === session;
    setBusy(true);
    setNotice("Preparing your picture…");
    try {
      const png = await normalizedPng(file);
      if (!current() || bridge.mode !== "tauri") return;
      const digest = await bridge.acp.avatarSave(png);
      if (!current()) return;
      if (typeof digest !== "string" || !/^[a-f0-9]{64}$/.test(digest)) throw Error("save");
      setNotice(setLocalPicture(scope, `file:${digest}`)
        ? "Picture saved on this device."
        : "The file is on this device, but Core could not save your choice. Try again.");
    } catch {
      if (current()) setNotice("Could not save this picture. Choose a PNG, JPEG or WebP up to 1 MB and 4,096 pixels per side.");
    } finally {
      if (current()) setBusy(false);
    }
  }
  return (
    <div role="group" aria-label={label} style={{ display: "flex", flexWrap: "wrap", gap: 6, padding: "8px 0" }}>
      {presetsFor(scope).map((preset) => (
        <button type="button" key={preset} className="btn btn-ghost btn-sm" aria-label={presetName(preset)} title={presetName(preset)}
          aria-pressed={selected === preset} onClick={() => choose(preset)}
          style={{ padding: 3, borderRadius: 999, border: "2px solid " + (selected === preset ? "var(--accent-deep)" : "var(--line-1)") }}>
          <LocalImage value={preset} size={26}>{preset}</LocalImage>
        </button>
      ))}
      {bridge.mode === "tauri" ? (
        <label style={{ flexBasis: "100%", minWidth: 0 }}>
          Upload a picture · PNG, JPEG or WebP up to 1 MB
          <input type="file" accept="image/png,image/jpeg,image/webp" disabled={busy} style={{ display: "block", maxWidth: "100%" }}
            onChange={(event) => {
              const file = event.currentTarget.files?.[0];
              event.currentTarget.value = "";
              if (file) void upload(file);
            }} />
          <small>Core saves a square copy on this device. Restoring or signing out clears the choice and leaves the file here.</small>
        </label>
      ) : <span>Uploads are available in the desktop app.</span>}
      {notice && <span role="status">{notice}</span>}
      <button type="button" className="btn btn-ghost btn-sm" disabled={!selected && !busy} onClick={() => choose(null)}>
        Restore original
      </button>
    </div>
  );
}

export function PicturePicker({ scope, label }: { scope: PictureKey | null; label: string }) {
  const [open, setOpen] = useState(false);
  if (!scope) return null;
  return (
    <details onToggle={(e) => setOpen(e.currentTarget.open)} style={{ fontSize: 12, color: "var(--tx-2)" }}>
      <summary style={{ cursor: "pointer" }}>{label}</summary>
      <p>Visible only on this device until sign-out. Profiles and permissions stay unchanged.</p>
      {open && <Choices key={scope} scope={scope} label={label} />}
    </details>
  );
}

type RosterProps = {
  viewer: string | null;
  group: string;
  roster: readonly { address: string; role: string }[];
  nameOf: (address: string) => string;
};

/** Only the signed-in viewer's local decoration changes. Hide non-roster and agent identities. */
export function MemberPictures({ viewer, group, roster, nameOf }: RosterProps) {
  const [member, setMember] = useState("");
  if (!pictureKey(viewer, ["group", group])) return null;
  const members = roster.filter((r) => r.role !== "agent" && /^0x[a-f0-9]{40}$/i.test(r.address));
  if (!members.length) return null;
  const address = members.find((r) => r.address === member)?.address;
  const scope = address ? pictureKey(viewer, ["member", group, address]) : null;
  return (
    <details style={{ fontSize: 12, color: "var(--tx-2)" }}>
      <summary style={{ cursor: "pointer" }}>Local member pictures</summary>
      <p>Only you see these pictures. They do not verify a person or change anyone’s profile.</p>
      <label>
        Choose a group member
        <select className="input" style={{ width: "100%" }} value={address ?? ""} onChange={(e) => setMember(e.target.value)}>
          <option value="">Select a member</option>
          {members.map((r) => (
            <option key={r.address} value={r.address}>{nameOf(r.address)} · {r.address}</option>
          ))}
        </select>
      </label>
      {scope && <Choices key={scope} scope={scope} label="Local member picture" />}
    </details>
  );
}
