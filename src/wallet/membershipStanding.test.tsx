// L0-WP29 (owner decision D4): the Wallet's membership standing line.
//   - The sentence and next step are core's, shown as given; this view adds none of its own.
//   - The sponsor's code is under "Details for support" only, never in the sentence.
//   - When core has nothing to say (an older identity service, another network, a failed read,
//     outside the desktop app) nothing is rendered and nothing is guessed.
//   - "Verify identity" is offered only when verifying is the next step.
// Data source of every state here: the `membership_standing` command (a test double below).
import { describe, it, expect, vi } from "vitest";
import { act } from "react";
import { createRoot } from "react-dom/client";
import { renderToStaticMarkup } from "react-dom/server";
import { MembershipStandingLine, MembershipStandingView } from "./MembershipStandingLine";
import { isKycRefusal, loadMembershipStanding, standingNeedsVerify, type StandingIo, type StandingView } from "./membershipStanding";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const FACTS: StandingView["facts"] = {
  signedIn: true,
  kyc: "verified",
  memberKey: true,
  account: "bound",
  deployed: true,
  commitment: "committed",
  minted: false,
};

function view(over: Partial<StandingView> & { code?: string; text?: string; next?: string | null; ok?: boolean } = {}): StandingView {
  const { code, text, next, ok, ...rest } = over;
  return {
    applies: true,
    copy: {
      code: code ?? "kyc_needs_review",
      text: text ?? "Your identity verification is still in review: a person at Citrate is checking it.",
      next: next === undefined ? "You do not need to do anything now. Check again later." : next,
      ok: ok ?? false,
    },
    facts: FACTS,
    detail: null,
    ...rest,
  };
}

const io = (answer: () => Promise<unknown>, mode: "tauri" | "sim" = "tauri"): StandingIo & { calls: string[] } => {
  const calls: string[] = [];
  return {
    mode,
    calls,
    invoke: async <T,>(cmd: string) => {
      calls.push(cmd);
      return (await answer()) as T;
    },
  };
};

describe("Feature: the standing line shows core's sentence and next step", () => {
  it("renders the sentence, the next step and the standing code as data", () => {
    const html = renderToStaticMarkup(<MembershipStandingView view={view()} busy={false} onRefresh={() => {}} />);
    expect(html).toContain('data-testid="membership-standing"');
    expect(html).toContain('data-standing="kyc_needs_review"');
    expect(html).toContain("still in review");
    expect(html).toContain("You do not need to do anything now. Check again later.");
    expect(html).toContain("Check again");
  });

  it("a finished membership has no next step line", () => {
    const html = renderToStaticMarkup(
      <MembershipStandingView view={view({ code: "member", text: "Your membership is minted and your identity verification is current.", next: null, ok: true })} busy={false} onRefresh={() => {}} />,
    );
    expect(html).toContain("Your membership is minted");
    expect(html).not.toContain("membership-standing-next");
  });

  it("the sponsor's code is under Details for support only, never in the sentence", () => {
    const html = renderToStaticMarkup(
      <MembershipStandingView view={view({ detail: "sponsor: -32001 kyc_refused" })} busy={false} onRefresh={() => {}} />,
    );
    const at = html.indexOf("<details>");
    expect(at).toBeGreaterThan(0);
    expect(html.slice(0, at)).not.toContain("kyc_refused");
    expect(html.slice(0, at)).not.toContain("-32001");
    expect(html.slice(at)).toContain("Details for support");
    expect(html.slice(at)).toContain("sponsor: -32001 kyc_refused");
    // With no code there is no details block at all.
    expect(renderToStaticMarkup(<MembershipStandingView view={view()} busy={false} onRefresh={() => {}} />)).not.toContain("<details>");
  });

  it("renders nothing when core has nothing to say", () => {
    const none = [null, view({ applies: false }), { ...view(), copy: null }];
    for (const v of none) {
      expect(renderToStaticMarkup(<MembershipStandingView view={v} busy={false} onRefresh={() => {}} />)).toBe("");
    }
  });
});

describe("Feature: Verify identity is offered only when verifying is the next step", () => {
  const offered = ["kyc_not_started", "kyc_started", "kyc_rejected", "kyc_revoked", "kyc_expired", "kyc_not_adult", "kyc_no_person"];
  const notOffered = ["kyc_pending", "kyc_needs_review", "kyc_person_revoked", "signed_out", "no_commitment", "commitment_queued", "no_member_account", "account_not_bound", "account_not_deployed", "not_minted", "member"];

  it("for a verification the member can start or redo", () => {
    for (const code of offered) {
      expect(standingNeedsVerify(view({ code })), code).toBe(true);
      const html = renderToStaticMarkup(<MembershipStandingView view={view({ code })} busy={false} onRefresh={() => {}} onVerify={() => {}} />);
      expect(html, code).toContain("membership-standing-verify");
    }
  });

  it("not while it is in review, and not for a later step", () => {
    for (const code of notOffered) {
      expect(standingNeedsVerify(view({ code })), code).toBe(false);
      const html = renderToStaticMarkup(<MembershipStandingView view={view({ code })} busy={false} onRefresh={() => {}} onVerify={() => {}} />);
      expect(html, code).not.toContain("membership-standing-verify");
    }
    expect(standingNeedsVerify(null)).toBe(false);
  });

  it("not without a way to open the flow", () => {
    const html = renderToStaticMarkup(<MembershipStandingView view={view({ code: "kyc_expired" })} busy={false} onRefresh={() => {}} />);
    expect(html).not.toContain("membership-standing-verify");
  });
});

describe("Feature: reading the standing never guesses", () => {
  it("asks core's membership_standing command and returns its view", async () => {
    const v = view();
    const i = io(async () => v);
    expect(await loadMembershipStanding(i)).toEqual(v);
    expect(i.calls).toEqual(["membership_standing"]);
  });

  it("is null outside the desktop app, and core is not asked", async () => {
    const i = io(async () => view(), "sim");
    expect(await loadMembershipStanding(i)).toBeNull();
    expect(i.calls).toEqual([]);
  });

  it("is null on a network with no member accounts, when core has no sentence, and when the read fails", async () => {
    expect(await loadMembershipStanding(io(async () => view({ applies: false })))).toBeNull();
    expect(await loadMembershipStanding(io(async () => ({ ...view(), copy: null })))).toBeNull();
    expect(
      await loadMembershipStanding(
        io(async () => {
          throw new Error("command membership_standing not found");
        }),
      ),
    ).toBeNull();
  });

  it("only the sponsor's KYC code is a KYC refusal", () => {
    expect(isKycRefusal("sponsor: -32001 kyc_refused")).toBe(true);
    expect(isKycRefusal("sponsor: -32001 paymaster_paused")).toBe(false);
    expect(isKycRefusal("bundler: -32001 kyc_refused")).toBe(false);
    expect(isKycRefusal("sponsor: -32001 not_kyc_refused_x")).toBe(false);
    expect(isKycRefusal(null)).toBe(false);
    expect(isKycRefusal(undefined)).toBe(false);
  });
});

describe("Feature: the mounted line reads once, and again on Check again", () => {
  it("shows nothing until core answers, then the sentence; Check again re-reads; Verify opens the flow", async () => {
    let current: StandingView | null = view({ code: "kyc_expired", text: "Your identity verification has expired.", next: "Verify again from the Wallet to renew it." });
    const i = io(async () => current);
    const onVerify = vi.fn();
    const host = document.createElement("div");
    document.body.appendChild(host);
    const root = createRoot(host);
    await act(async () => {
      root.render(<MembershipStandingLine io={i} onVerify={onVerify} />);
    });
    await act(async () => {});
    expect(i.calls).toEqual(["membership_standing"]);
    expect(host.textContent).toContain("Your identity verification has expired.");
    expect(host.textContent).toContain("Verify again from the Wallet to renew it.");

    const verify = host.querySelector('[data-testid="membership-standing-verify"]') as HTMLButtonElement;
    await act(async () => {
      verify.click();
    });
    expect(onVerify).toHaveBeenCalledTimes(1);

    current = view({ code: "kyc_pending", text: "Your identity verification is being checked.", next: "This usually finishes on its own. Check again in a few minutes." });
    const again = host.querySelector('[data-testid="membership-standing-refresh"]') as HTMLButtonElement;
    await act(async () => {
      again.click();
    });
    await act(async () => {});
    expect(i.calls).toEqual(["membership_standing", "membership_standing"]);
    expect(host.textContent).toContain("being checked");
    expect(host.querySelector('[data-testid="membership-standing-verify"]')).toBeNull();

    // A later read with nothing to say removes the line (it never keeps a stale sentence).
    current = null;
    await act(async () => {
      (host.querySelector('[data-testid="membership-standing-refresh"]') as HTMLButtonElement).click();
    });
    await act(async () => {});
    expect(host.innerHTML).toBe("");

    await act(async () => {
      root.unmount();
    });
    host.remove();
  });
});
