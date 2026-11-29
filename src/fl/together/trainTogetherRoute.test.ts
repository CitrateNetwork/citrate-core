// L8-WP11a: Groups > Train together is registered by L8 (src/shell/routes/l8.tsx) as a Groups tab,
// so the setup card's route resolves to the Train together view.
import { describe, expect, it } from "vitest";
import { TRAIN_TOGETHER_SURFACE } from "../../shell/routes/l8";
import { registeredRoutes, surfaceForRoute } from "../../shell/routes/registry";
import { PLACES, resolveRoute } from "../../shell/places";
import { TRAIN_TOGETHER_ROUTE, trainTogetherCard } from "./trainTogetherCard";

describe("Train together route", () => {
  it("is registered by L8 as a Groups tab", () => {
    expect(registeredRoutes()).toContain(TRAIN_TOGETHER_ROUTE);
    expect(surfaceForRoute(TRAIN_TOGETHER_ROUTE)).toMatchObject({ lane: "L8", tab: { place: "groups", label: "Train together" } });
    expect(PLACES.find((p) => p.id === "groups")?.tabs.some((t) => t.route === TRAIN_TOGETHER_ROUTE)).toBe(true);
    expect(TRAIN_TOGETHER_SURFACE.route).toBe(TRAIN_TOGETHER_ROUTE);
  });

  it("the card's route resolves to it", () => {
    const a = trainTogetherCard.action;
    expect(a.kind === "route" && resolveRoute(a.route)).toEqual({ route: TRAIN_TOGETHER_ROUTE });
  });
});
