// L8 route and surface declarations (planset v060, lanes/L0_INTEGRATION_SEAMS.md 3.5, L0-WP08).
// L8 owns this file (.agentile/v60-ownership.map); no other lane edits it. A screen is declared
// with registerSurfaces([{ route, lane: "L8", render, tab?, register? }]) from ./registry, which
// refuses a built-in, taken or sub-strip route (registry.test.ts fails any lane but L8 here). render
// runs as a component body, so it may call hooks. A tab with no content yet renders NotAvailableYet
// (Rule 1); never import ../PlaceView here (it loads this file). In dev, a hot reload of this file
// registers its routes again and the registry refuses them as taken: reload the page.
//
// L8-WP11a: Groups > Train together, the public round view (src/fl/together). The setup card
// "train-together" routes here.
import { createElement } from "react";
import { TrainTogetherView } from "../../fl/together/TrainTogetherView";
import { TRAIN_TOGETHER_ROUTE } from "../../fl/together/trainTogetherCard";
import { registerSurfaces, type SurfaceDecl } from "./registry";

export const TRAIN_TOGETHER_SURFACE: SurfaceDecl = {
  route: TRAIN_TOGETHER_ROUTE,
  lane: "L8",
  tab: { place: "groups", label: "Train together", order: 15 },
  render: () => createElement(TrainTogetherView),
};

registerSurfaces([TRAIN_TOGETHER_SURFACE]);
