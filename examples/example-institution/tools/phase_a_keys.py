"""Generate Example Institution phase A test keys.

Writes secrets to <out_dir>/.secrets/phase-a.json (chmod 600) and public parts to
<out_dir>/phase-a.public.json. Prints only public values. Refuses to overwrite.
Testnet only. Usage: python3 -I phase_a_keys.py <out_dir>
"""
import hashlib, json, os, secrets, sys

P = 2**256 - 2**32 - 977
N = 0xFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFEBAAEDCE6AF48A03BBFD25E8CD0364141
G = (0x79BE667EF9DCBBAC55A06295CE870B07029BFCDB2DCE28D959F2815B16F81798,
     0x483ADA7726A3C4655DA4FBFC0E1108A8FD17B448A68554199C47D08FFB10D4B8)

def add(a, b):
    if a is None: return b
    if b is None: return a
    if a[0] == b[0] and (a[1] + b[1]) % P == 0: return None
    if a == b:
        l = 3 * a[0] * a[0] * pow(2 * a[1], -1, P) % P
    else:
        l = (b[1] - a[1]) * pow(b[0] - a[0], -1, P) % P
    x = (l * l - a[0] - b[0]) % P
    return (x, (l * (a[0] - x) - a[1]) % P)

def mul(k, pt=G):
    r = None
    while k:
        if k & 1: r = add(r, pt)
        pt = add(pt, pt)
        k >>= 1
    return r

def new_secret():
    while True:
        k = int.from_bytes(secrets.token_bytes(32), "big")
        if 0 < k < N: return k

CHARSET = "qpzry9x8gf2tvdw0s3jn54khce6mua7l"
def polymod(values):
    gen = [0x3B6A57B2, 0x26508E6D, 0x1EA119FA, 0x3D4233DD, 0x2A1462B3]
    chk = 1
    for v in values:
        b = chk >> 25
        chk = (chk & 0x1FFFFFF) << 5 ^ v
        for i in range(5):
            chk ^= gen[i] if (b >> i) & 1 else 0
    return chk
def bech32(hrp, data8):
    acc, bits, data = 0, 0, []
    for b in data8:
        acc = (acc << 8) | b; bits += 8
        while bits >= 5:
            bits -= 5; data.append((acc >> bits) & 31)
    if bits: data.append((acc << (5 - bits)) & 31)
    hx = [ord(c) >> 5 for c in hrp] + [0] + [ord(c) & 31 for c in hrp]
    pm = polymod(hx + data + [0] * 6) ^ 1
    return hrp + "1" + "".join(CHARSET[d] for d in data + [(pm >> 5 * (5 - i)) & 31 for i in range(6)])

def nostr_key():
    k = new_secret(); pt = mul(k)
    xonly = pt[0].to_bytes(32, "big")
    return {"nsec": bech32("nsec", k.to_bytes(32, "big"))}, {"pubkey_hex": xonly.hex(), "npub": bech32("npub", xonly)}

def compressed_key():
    k = new_secret(); pt = mul(k)
    pub = bytes([2 + (pt[1] & 1)]) + pt[0].to_bytes(32, "big")
    return {"secret_hex": k.to_bytes(32, "big").hex()}, {"pubkey": pub.hex()}

def main():
    out = sys.argv[1]
    sec_dir = os.path.join(out, ".secrets")
    sec_path = os.path.join(sec_dir, "phase-a.json")
    pub_path = os.path.join(out, "phase-a.public.json")
    if os.path.exists(sec_path):
        sys.exit("phase-a.json already exists; not overwriting")
    # Sanity: 1*G must round-trip.
    assert mul(1) == G and mul(N) is None
    secret, public = {"network": "testnet only"}, {"network": "testnet only"}
    for role in ["treasurer", "board1", "board2", "board3", "member", "issuer"]:
        s, p = nostr_key(); secret[f"nostr_{role}"] = s; public[f"nostr_{role}"] = p
    s, p = compressed_key(); secret["cashu_treasurer_p2pk"] = s; public["cashu_treasurer_p2pk"] = p
    s, p = compressed_key(); secret["cashu_treasurer_refund"] = s; public["cashu_treasurer_refund"] = p
    pre = secrets.token_bytes(32)
    secret["grant_preimage_hex"] = pre.hex()
    public["grant_hash"] = hashlib.sha256(pre).hexdigest()
    os.makedirs(sec_dir, exist_ok=True); os.chmod(sec_dir, 0o700)
    fd = os.open(sec_path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    with os.fdopen(fd, "w") as f: json.dump(secret, f, indent=2); f.write("\n")
    with open(pub_path, "w") as f: json.dump(public, f, indent=2); f.write("\n")
    print(json.dumps(public, indent=2))

main()
