// WP 068-4. The daemon's cluster_status / cluster_peers identify connected devices.
// A selected group's roster may supply display names. Never infer a link from fleet
// pairings, or training participation, membership claims or custody from a connection.
import { useEffect, useMemo, useState } from "react";
import { bridge } from "../bridge";
import type { GroupMember } from "../bridge/domains";
import type { ClusterState } from "../shell/slices/cluster";
import { clusterSlice, loadMeshStatus, reloadCluster } from "../shell/slices/cluster";
import { groupActivitySessionEpoch } from "./groups/groupActivity";
import { cleanName } from "./groups/groupNames";
import { canNick } from "./groups/memberRoles";
import { FRESH_MS } from "./node/nodeWords";
import { peersRead, type PeersRead } from "./clusterBoard";
import { ClusterMap, THIS_MACHINE } from "./ClusterMap";
import { peerStateLabel } from "./clusterReachability";
import "./clusterConnections.css";

const norm = (a: string) => a.replace(/^0x/i, "").toLowerCase();
const short = (a: string) => a.length > 16 ? `${a.slice(0, 8)}…${a.slice(-6)}` : a;

export function clusterReading(st: ClusterState, desktop: boolean, now: number): PeersRead {
  const read = peersRead(st);
  const unknown = (reason: string): PeersRead => ({ kind: "unknown", reason });
  if (!desktop) return unknown("group connections require the desktop app");
  if (read.kind === "unknown") return read;
  if (!st.status || st.status.groupId !== st.selectedId) return unknown("waiting for this group's status");
  const at = st.peersReadAt;
  if (!at || !Number.isFinite(at) || now < at || now - at > FRESH_MS) return unknown("stale snapshot. Refresh to check connections");
  if (!st.mesh) return unknown("mesh status unavailable");
  if (st.status.total !== st.peers.length || st.status.online !== st.peers.filter(p => p.online).length)
    return unknown("the roster and status counts disagree. Refresh to check connections");
  return read;
}

/** Invalidate both the map and the device inspector when a snapshot ages out. */
export function useClusterReading(st: ClusterState, desktop: boolean, orchard: boolean) {
  const [, tick] = useState(0);
  useEffect(() => {
    if (!orchard || !st.peersReadAt) return;
    const expires = st.peersReadAt + FRESH_MS + 1 - Date.now();
    if (expires <= 0 || expires > FRESH_MS + 1) return;
    const timer = window.setTimeout(() => tick(n => n + 1), expires);
    return () => window.clearTimeout(timer);
  }, [st.peersReadAt, orchard]);
  return orchard ? clusterReading(st, desktop, Date.now()) : peersRead(st);
}

interface Props {
  st: ClusterState;
  read: PeersRead;
  desktop: boolean;
  viewer: string | null;
  selected: string;
  select: (id: string) => void;
  labels: ReadonlyMap<string, string>;
  pairedCount: number | null;
}

// groups_list contains only IDs and titles. groups_roster supplies the daemon's
// signed labels. Never reuse labels across accounts or even two reads of one group.
function useConnectionRoster(st: ClusterState, read: PeersRead, desktop: boolean, viewer: string | null) {
  const { selectedId, peers, peersReadAt, status, groups } = st;
  const groupId = desktop && viewer && read.kind === "read" && peers.length ? selectedId : null;
  const epoch = groupActivitySessionEpoch();
  const scope = useMemo(() => groupId ? { groupId, viewer, epoch, peers, peersReadAt, status, groups } : null,
    [groupId, viewer, epoch, peers, peersReadAt, status, groups]);
  const [result, setResult] = useState<{ scope: NonNullable<typeof scope>; members: Map<string, GroupMember> } | null>(null);
  useEffect(() => {
    setResult(null);
    if (!scope) return;
    let active = true;
    const current = () => {
      const now = clusterSlice.get();
      return active && groupActivitySessionEpoch() === scope.epoch && now.selectedId === scope.groupId
        && now.groups === scope.groups && now.status === scope.status && now.peers === scope.peers
        && now.peersReadAt === scope.peersReadAt && clusterReading(now, desktop, Date.now()).kind === "read";
    };
    if (!current()) return;
    void bridge.groups.roster(scope.groupId).then(rows => {
      if (current()) setResult({ scope, members: new Map(rows.map(m => [norm(m.address), m])) });
    }).catch(() => { /* Optional names unavailable. The peer addresses still identify the devices. */ });
    return () => { active = false; };
  }, [scope, desktop]);
  return result && result.scope === scope ? result.members : null;
}

export function ClusterConnections({ st, read, desktop, viewer, selected, select, labels, pairedCount }: Props) {
  const [connectedOnly, setConnectedOnly] = useState(false);
  const byAddress = useConnectionRoster(st, read, desktop, viewer);
  const connected = st.mesh?.on === true;
  const known = read.kind === "read";
  const peers = known ? st.peers : [];
  const online = connected ? peers.filter(p => p.online) : [];
  const shown = connected && connectedOnly ? online : peers;
  const owners = new Set(online.map(p => norm(p.member || p.address)));
  const stamp = known && st.peersReadAt ? new Date(st.peersReadAt).toLocaleTimeString() : null;
  return (
    <details open className="orchard-links" data-testid="orchard-connections">
      <summary>Group connections</summary>
      <div className="oc-head">
        <div role="status">
          {read.kind === "unknown" ? (
            <span>{st.loading ? "Reading the cluster…" : `Unknown · ${read.reason}`}</span>
          ) : (
            <strong>{connected ? `${online.length} of ${peers.length} peers connected · ${owners.size} member ${owners.size === 1 ? "address" : "addresses"} online` : "Mesh off on this device"}</strong>
          )}
          {stamp && <span>Cluster daemon · Checked {stamp} · {st.status?.sharedFiles.length} shared files</span>}
        </div>
        <button type="button" className="btn btn-sm" disabled={!desktop || !st.selectedId || st.loading}
          onClick={() => { void loadMeshStatus(); void reloadCluster(); }}>Refresh connections</button>
      </div>
      {known && (
        <div className="oc-layout">
          <div className="oc-map"><ClusterMap peers={peers} meshOn={connected} selected={selected} labels={labels} /></div>
          <div className="oc-list">
            <div className="oc-tools">
              <button type="button" className="btn btn-sm" aria-pressed={selected === THIS_MACHINE} onClick={() => select(THIS_MACHINE)}>This machine</button>
              {connected && peers.length > 0 && (
                <label><input type="checkbox" checked={connectedOnly} onChange={e => setConnectedOnly(e.currentTarget.checked)} />Connected only</label>
              )}
            </div>
            <div role="group" aria-label="Group devices" className="oc-rows">
              {!shown.length && <p>{peers.length ? "No connected peers in this snapshot." : "No other peers on this group’s roster."}</p>}
              {shown.map(p => {
                const address = p.member || p.address;
                const member = byAddress?.get(norm(address));
                const issuer = member?.nickBy ? byAddress?.get(norm(member.nickBy)) : undefined;
                const nick = issuer && issuer !== member && canNick(issuer.role, member?.role) ? cleanName(member?.nick) : null;
                const name = nick || cleanName(member?.name);
                return (
                  <button type="button" key={p.address} aria-pressed={selected === p.address} onClick={() => select(p.address)}>
                    <span className="oc-dot" data-up={connected && p.online} aria-hidden="true" />
                    <span>
                      <strong><bdi>{name || labels.get(p.address) || short(address)}</bdi></strong>
                      {nick && issuer && <span>Nickname set by <bdi title={issuer.address}>{short(issuer.address)}</bdi></span>}
                      <span>{connected ? peerStateLabel(p) : "mesh off"}</span>
                      <span>Member <bdi title={address}>{selected === p.address ? address : short(address)}</bdi></span>
                      {p.member && <span>Device <bdi title={p.address}>{selected === p.address ? p.address : short(p.address)}</bdi></span>}
                    </span>
                  </button>
                );
              })}
            </div>
          </div>
        </div>
      )}
      <p className="oc-foot">
        {pairedCount === null ? "Pairing count unknown." : `${pairedCount} paired ${pairedCount === 1 ? "machine" : "machines"} in your fleet.`}
        {" "}Pairing does not establish a connection. Group addresses identify private mesh peers, independent of training and chain peers.
      </p>
    </details>
  );
}
