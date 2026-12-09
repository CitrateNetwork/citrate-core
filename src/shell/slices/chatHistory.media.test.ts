import { describe, expect, it } from "vitest";
import type { MediaAttachment } from "../../components/mediaIntake";
import type { ChatMsg } from "../state";
import { archivable, upsertThread } from "./chatHistory";

const media: MediaAttachment = {
  id: "file-1",
  kind: "image",
  mime: "image/png",
  name: "diagram.png",
  bytes: 42,
  sha256: "a".repeat(64),
  blobId: "b".repeat(32),
  source: "paste",
};

const member = (files: MediaAttachment[]): ChatMsg => ({
  id: "m1", who: "You", text: "Review this image", chips: [], streaming: false, media: files,
});

describe("sealed chat history media metadata", () => {
  it("retains attached chips across archive and reload without retaining unexpected fields", () => {
    const input = { ...media, path: "/private/owner/file.png" } as MediaAttachment;
    const archived = archivable([member([input])]);
    const restored = JSON.parse(JSON.stringify(archived)) as ChatMsg[];
    expect(restored[0].media).toEqual([media]);
    expect(JSON.stringify(restored)).not.toContain("/private/owner/file.png");
  });

  it("records a changed attachment even when message text and id are unchanged", () => {
    const before = upsertThread([], "thread-1", [member([media])], 100);
    const replacement = { ...media, id: "file-2", name: "new.png" };
    const after = upsertThread(before, "thread-1", [member([replacement])], 200);
    expect(after[0].updatedAt).toBe(200);
    expect(after[0].msgs[0].media).toEqual([replacement]);
  });
});
