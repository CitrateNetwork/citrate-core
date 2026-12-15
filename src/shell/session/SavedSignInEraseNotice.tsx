// L3-WP19d: the notice for a sign-out whose erase is still owed (./signOut.ts), for a sign-in
// step that is not the launch gate (the gate shows it itself). Renders nothing otherwise.
import { useAuthResume } from "./resume";
import { eraseNotice } from "./signOut";

export function SavedSignInEraseNotice() {
  const { authResume, ended } = useAuthResume();
  const notice = authResume === "signedOut" ? eraseNotice(ended) : null;
  if (!notice) return null;
  return (
    <div role="status" data-sign-out-notice={ended ?? undefined} style={{ fontSize: 13.5, fontWeight: 500, lineHeight: 1.55, color: "var(--tx-1)" }}>
      {notice}
    </div>
  );
}
