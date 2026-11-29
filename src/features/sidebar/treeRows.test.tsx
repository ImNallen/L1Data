// @vitest-environment jsdom
import { cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, expect, it, vi } from "vitest";
import { buildCatalogView, useCatalog } from "../../state/catalog";
import { dbKey } from "../../state/dbKey";
import { useLive } from "../../state/live";
import { useWorkspace } from "../../state/workspace";
import { connectedState, connectionConfig, databaseState } from "../../testing/connections";
import { ConnectionTreeHarness } from "../../testing/ConnectionTreeHarness";
import { shopCatalog } from "../../testing/shopCatalog";

beforeAll(() => {
  Element.prototype.scrollIntoView = () => {};
  vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockImplementation(function (this: HTMLElement) {
    return this.hasAttribute("data-index") ? 28 : 2000;
  });
});

beforeEach(() => {
  useLive.setState({ connections: { p: connectedState("p", [databaseState("shop", true, ["public"])]) } });
  const view = buildCatalogView(shopCatalog("p", 1));
  useCatalog.setState({ views: { [dbKey(view.catalog.db)]: view } });
});

afterEach(() => {
  cleanup();
  useWorkspace.setState(useWorkspace.getInitialState(), true);
  useLive.setState(useLive.getInitialState(), true);
  useCatalog.setState(useCatalog.getInitialState(), true);
});

function renderTree(tintConnections: boolean) {
  useWorkspace.setState((s) => ({
    configs: { p: { ...connectionConfig("p", "prod"), color: "red" }, d: connectionConfig("d", "dev") },
    settings: { ...s.settings, tintConnections },
  }));
  render(<ConnectionTreeHarness />);
}

const RED = "rgb(239, 68, 68)";
const rowPaths = (el: HTMLElement) =>
  within(el)
    .queryAllByRole("treeitem")
    .map((r) => r.dataset.testid);
const prodRows = () => screen.getAllByRole("treeitem").filter((r) => r.dataset.testid?.startsWith("tree-node-prod"));
const hasRedDot = () => [...document.querySelectorAll<HTMLElement>("[style]")].some((el) => el.style.backgroundColor === RED);

it("shades a colored connection and every row open under it as one block, without its dot, while tinting is on", () => {
  renderTree(true);
  const tint = screen.getByTestId("conn-tint-prod");
  expect(tint.style.backgroundColor).toBe(`color-mix(in srgb, ${RED} 10%, transparent)`);
  expect(prodRows().length).toBeGreaterThan(3);
  expect(rowPaths(tint)).toEqual(prodRows().map((r) => r.dataset.testid));
  expect(screen.queryByTestId("conn-tint-dev")).toBeNull();
  expect(hasRedDot()).toBe(false);
});

it("keeps the color dot and draws no shading while tinting is off", () => {
  renderTree(false);
  expect(screen.queryByTestId("conn-tint-prod")).toBeNull();
  expect(hasRedDot()).toBe(true);
});

it("keeps a long relation's suffix visible and names its full catalog path", () => {
  const catalog = shopCatalog("p", 1);
  const relation = catalog.schemas.find((s) => s.name === "public")?.relations[0];
  if (!relation) throw new Error("The shop fixture needs a relation");
  relation.name = "customer_orders_archived_2026";
  useCatalog.setState({ views: { [dbKey(catalog.db)]: buildCatalogView(catalog) } });
  renderTree(false);
  const item = screen.getByTestId("tree-node-prod/shop/public/customer_orders_archived_2026");
  expect(item.title).toBe("prod / shop / public / customer_orders_archived_2026");
  expect(item.getAttribute("aria-description")).toBe("prod / shop / public / customer_orders_archived_2026");
  expect(item.querySelector(".sr-only")?.textContent).toBe("customer_orders_archived_2026");
  expect(item.querySelector("bdi")?.textContent).toBe("rchived_2026");
});
