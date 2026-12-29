// Verifies OpenPGP signatures of yt-dlp releases (RFC 9580, version 4, RSA with SHA-512).

import { createPublicKey, verify } from "node:crypto";

// AC0CBBE6848D6A873464AF4E57CF65933B5A7581, from https://github.com/yt-dlp/yt-dlp/blob/master/public.key
const MODULUS = `
  f4ac5f738c63c0b74b6196de42d5e6f371c0155fb35bd6ff9ea908e4f961197531135428375803399e002b947766fdf66acd480efa9018ac1eb418a7
  a0edf7d40dff92d1714a11975e44b61e01aaaa2a14a26d56a50e3bce04ecedbb75bad3b1cb113400a80ef04cfb88b765aa9a92fad0d21ccabdbb2f1a
  a681d37798dbd9da22cef9b3f49ca47f0be3e013d1f8cadcb00dad76cccc7a3e66429d538e3aee97644166754c71750f5f143a9df4b701298d8b0ce7
  12628d6c698d185a26561edcd5a19bb590ece39d2e458eaff204724b2260c7ee93711e6eecfcf9dababa66405b4316bba4b7eda58439e9294986aff2
  3fdc81ea1ff5fef673e84b8ba2a90e47a5b941f012bee167e96a2120ef92e7bee38f7d920f298c976bfd00ed0a2333080eac3f3ca334fe54290a9242
  7e8a35d9ee01cd8e670169474a2bb7c320439823adcbc9ce905a41904e28057df4945d61c308ef5a5cd84fdde8ea15680632d094b2b6e4709916b966
  3bab9011cbfd391db48cdcae0353d7aab67c66895d5643c9d7b88f49809411be1e4f4e49f2e4bb71ab3726aaf58ef538c705baecd7804f10ef5f717c
  4a2ff08505bcd70d2bef02002b76aaa53289dc43fca271395f2faab327c10a162a96d7840c4dd027e92bae653a1d5c24e2227c284fb5a38ee14f28a7
  6f7c7d463f86e7a9dcd39f32f10920c812d7f27cfb085fef4623b26493fcd98d
`.replace(/\s/g, "");

const key = createPublicKey({
  key: { kty: "RSA", n: Buffer.from(MODULUS, "hex").toString("base64url"), e: "AQAB" },
  format: "jwk",
});

export function isSigned(data, signature) {
  if (signature.length < 9 || signature[0] !== 0x89 || signature.readUInt16BE(1) !== signature.length - 3) return false;
  const body = signature.subarray(3);
  if (![4, 0, 1, 10].every((b, i) => body[i] === b)) return false;
  const hashed = 6 + body.readUInt16BE(4);
  if (body.length < hashed + 2) return false;
  const at = hashed + 2 + body.readUInt16BE(hashed) + 2;
  if (body.length < at + 2) return false;
  const number = body.subarray(at + 2);
  if (number.length !== Math.ceil(body.readUInt16BE(at) / 8) || number.length > MODULUS.length / 2) return false;
  const end = Buffer.from([4, 0xff, 0, 0, 0, 0]);
  end.writeUInt32BE(hashed, 2);
  const message = Buffer.concat([data, body.subarray(0, hashed), end]);
  return verify("sha512", message, key, Buffer.concat([Buffer.alloc(MODULUS.length / 2 - number.length), number]));
}
