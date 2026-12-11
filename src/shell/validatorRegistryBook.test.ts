// Lead decision (go-day, 2026-12-11): the validator registry the display reads follows the active
// network's book, ValidatorRegistryV2 when present, else ValidatorRegistry. V2 has none of the v1
// views (isActive, validatorInfo, activeSet, currentEpoch, minStake), so on a V2 book those reads are
// refused by name before any RPC call, and the display shows "—" with the reason.
import { describe, it, expect, vi, afterEach } from "vitest";
import book from "../../src-tauri/addresses/40204.json";

const readContract = vi.fn();
vi.mock("viem", async (orig) => ({
  ...(await orig<typeof import("viem")>()),
  createPublicClient: () => ({ readContract, getBlock: vi.fn() }),
}));

afterEach(() => {
  readContract.mockReset();
  vi.resetModules();
  vi.doUnmock("../../src-tauri/addresses/40204.json");
});

describe("the validator registry follows the book", () => {
  it("the shipped TOK1B book: ValidatorRegistryV2, and the v1 views are refused without an RPC call", async () => {
    const a = book.addresses as Record<string, string | undefined>;
    expect(a.ValidatorRegistry).toBeUndefined();
    const m = await import("./chainTruth");
    expect(m.VALIDATOR_REGISTRY).toBe(a.ValidatorRegistryV2);
    expect(m.VALIDATOR_REGISTRY_IS_V2).toBe(true);
    const reads = m.createChainReads();
    await expect(reads.validatorCounts()).rejects.toThrow(m.V2_HAS_NO_V1_VIEWS);
    await expect(reads.minStakeWei()).rejects.toThrow(m.V2_HAS_NO_V1_VIEWS);
    await expect(reads.validatorActivation(("0x" + "11".repeat(32)) as `0x${string}`)).rejects.toThrow(m.V2_HAS_NO_V1_VIEWS);
    expect(readContract).not.toHaveBeenCalled();
  });

  it("a book with only ValidatorRegistry (the r1007 book): reads it with the v1 views", async () => {
    const r1007 = (await import("../fl/fixtures/r1007-book.json")).default as { addresses: Record<string, string> };
    vi.resetModules();
    vi.doMock("../../src-tauri/addresses/40204.json", () => ({ default: r1007 }));
    const m = await import("./chainTruth");
    expect(m.VALIDATOR_REGISTRY).toBe(r1007.addresses.ValidatorRegistry);
    expect(m.VALIDATOR_REGISTRY_IS_V2).toBe(false);
    readContract.mockResolvedValueOnce(10n ** 21n);
    await expect(m.createChainReads().minStakeWei()).resolves.toBe(10n ** 21n);
    expect(readContract).toHaveBeenCalledWith(expect.objectContaining({ address: r1007.addresses.ValidatorRegistry, functionName: "minStake" }));
  });
});
