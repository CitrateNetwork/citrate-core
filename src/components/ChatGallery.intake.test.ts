import { expect, it } from "vitest";
import { galleryImages } from "./ChatGallery";
import type { ChatThread } from "../shell/slices/chatHistory";

it("ignores malformed legacy attachment values without breaking History", () => {
  for (const media of [null, {}, [null], ["text"], [12]]) {
    const threads = [{ id: "legacy", title: "Legacy", msgs: [{ media }] }] as unknown as ChatThread[];
    expect(galleryImages(threads)).toEqual([]);
  }
});

it("requires the lowercase blob identifiers accepted by native media storage", () => {
  const media = [{ source: "generated", kind: "image", blobId: "A".repeat(32), mime: "image/png" }];
  expect(galleryImages([{ id: "legacy", title: "Legacy", msgs: [{ media }] }] as unknown as ChatThread[])).toEqual([]);
});
