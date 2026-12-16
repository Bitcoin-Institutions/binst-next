// Arkade membership-token wallet (F5). Loaded lazily by index.html when a
// members page opens its token wallet; it exposes `window.__arkade`.
//
// Every method returns a JSON string: `{ ok: true, ... }` or
// `{ ok: false, error }`. Rust (`src/arkade.rs`) parses it. The Arkade SDK
// (about 0.9 MB) is fetched on the first call that needs it and shared by all
// later calls.
//
// Keys: one BIP-39 phrase per institution, kept in localStorage at
// `binst_next:v1:arkade:<inscription id>`. That is acceptable for signet test
// coins only, and the page says so.

const OPERATOR = "https://signet.arkade.sh";
const SDK_URL = new URL("../vendor/arkade/0.5.6/arkade-sdk.js", import.meta.url).href;
const KEY_PREFIX = "binst_next:v1:arkade:";
const INSCRIPTION = /^[0-9a-f]{64}i\d+$/;

let sdk = null;
const wallets = new Map();

/** The SDK, fetched once. A failed fetch is not remembered, so Retry works. */
function init() {
  sdk ||= import(SDK_URL).catch((e) => {
    sdk = null;
    throw e;
  });
  return sdk;
}

const json = (value) => JSON.stringify(value, (_, v) => (typeof v === "bigint" ? v.toString() : v));

function friendly(e) {
  const text = String((e && e.message) || e || "unknown error");
  if (/No inputs found/i.test(text)) {
    return "There is nothing to settle yet. Coins sent to the funding address need one confirmation first.";
  }
  if (/insufficient|not enough|no spendable/i.test(text)) {
    return "This wallet does not have enough sats for that. Fund it and settle first.";
  }
  return text;
}

async function guarded(fn) {
  try {
    return json({ ok: true, ...(await fn()) });
  } catch (e) {
    return json({ ok: false, error: friendly(e) });
  }
}

function keyFor(id) {
  if (!INSCRIPTION.test(String(id))) throw new Error("That is not an institution id.");
  return KEY_PREFIX + id;
}

function mnemonic(A, id) {
  const key = keyFor(id);
  let phrase = null;
  try {
    phrase = localStorage.getItem(key);
  } catch (_) {
    throw new Error("This browser blocks local storage, so the wallet key cannot be kept.");
  }
  if (!phrase) {
    phrase = A.generateMnemonic(A.wordlist);
    localStorage.setItem(key, phrase);
  }
  return phrase;
}

/** One wallet per institution, created on first use and kept referenced so its
 *  background renewal keeps running. */
function walletFor(id) {
  if (!wallets.has(id)) {
    const created = (async () => {
      const A = await init();
      const identity = A.MnemonicIdentity.fromMnemonic(mnemonic(A, id), { isMainnet: false });
      const db = `binst-arkade-signet-${id}`;
      return A.Wallet.create({
        identity,
        // The SDK's own default operator is the mainnet one.
        operatorProvider: new A.RestOperatorProvider(OPERATOR),
        storage: {
          walletRepository: new A.IndexedDBWalletRepository(db),
          contractRepository: new A.IndexedDBContractRepository(db),
        },
      });
    })();
    created.catch(() => wallets.delete(id));
    wallets.set(id, created);
  }
  return wallets.get(id);
}

async function snapshot(wallet) {
  const balance = await wallet.getBalance();
  return {
    ark: await wallet.getAddress(),
    boarding: await wallet.getBoardingAddress(),
    sats: {
      available: Number(balance.available),
      settled: Number(balance.settled),
      preconfirmed: Number(balance.preconfirmed),
      boardingConfirmed: Number(balance.boarding.confirmed),
      boardingUnconfirmed: Number(balance.boarding.unconfirmed),
    },
    assets: (balance.assets || []).map((a) => ({ assetId: a.assetId, amount: a.amount.toString() })),
  };
}

window.__arkade = {
  /** Fetch the SDK. Returns `{ ok, operator }`. */
  init: () => guarded(async () => (await init(), { operator: OPERATOR })),

  /** Open (or create) the institution's wallet; returns its addresses and balances. */
  open: (id) => guarded(async () => snapshot(await walletFor(id))),

  /** Move confirmed funding and preconfirmed coins into the next Ark round (about a minute). */
  settle: (id) =>
    guarded(async () => {
      const wallet = await walletFor(id);
      // With no argument the SDK picks every confirmed boarding input and
      // spendable coin itself. `settle({ inputs })` without `outputs` throws.
      return { txid: await wallet.settle() };
    }),

  /** Issue an asset: `spec = { amount, ticker, controlAssetId?, metadata }`. */
  issue: (id, specJson) =>
    guarded(async () => {
      const spec = JSON.parse(specJson);
      const wallet = await walletFor(id);
      const params = {
        amount: BigInt(spec.amount),
        metadata: { ticker: String(spec.ticker), decimals: 0, ...(spec.metadata || {}) },
      };
      if (spec.controlAssetId) params.controlAssetId = String(spec.controlAssetId);
      const issued = await wallet.assetManager.issue(params);
      return { assetId: issued.assetId, arkTxId: issued.arkTxId };
    }),

  /** Send units of an asset. Awarding a member is `amount = 1`. The
   *  recipient also receives the asset's small carrier output, so a member
   *  needs no sats of their own to pass the token on. */
  send: (id, address, assetId, amount) =>
    guarded(async () => {
      const A = await init();
      try {
        A.ArkAddress.decode(String(address).trim());
      } catch (_) {
        throw new Error("That is not an Arkade address.");
      }
      const wallet = await walletFor(id);
      const txid = await wallet.send({
        address: String(address).trim(),
        assets: [{ assetId: String(assetId), amount: BigInt(amount) }],
      });
      return { txid };
    }),

  /** Download the recovery phrase as a text file. Needs no SDK. */
  backup: async (id) => {
    try {
      const phrase = localStorage.getItem(keyFor(id));
      if (!phrase) return json({ ok: false, error: "This browser holds no wallet for this institution yet." });
      const text =
        "BINST Next: Arkade wallet backup (signet test coins only)\n" +
        `Institution: ${id}\n` +
        "Network: signet, operator https://signet.arkade.sh\n" +
        "Derivation: the Arkade SDK's MnemonicIdentity (BIP-86 Taproot, testnet coin type)\n" +
        `Recovery phrase: ${phrase}\n` +
        "Keep this file private. Anyone with the phrase controls the tokens.\n";
      const url = URL.createObjectURL(new Blob([text], { type: "text/plain" }));
      const link = document.createElement("a");
      link.href = url;
      link.download = `binst-arkade-signet-${id.slice(0, 8)}.txt`;
      document.body.appendChild(link);
      link.click();
      link.remove();
      setTimeout(() => URL.revokeObjectURL(url), 10_000);
      return json({ ok: true });
    } catch (e) {
      return json({ ok: false, error: friendly(e) });
    }
  },
};
