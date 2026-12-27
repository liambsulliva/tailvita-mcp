import type { ImageMetadata } from "astro";
import appConnect from "../assets/app-connect.webp";
import appOn from "../assets/app-on.webp";
import appOut from "../assets/app-out.webp";
import appQr from "../assets/app-qr.webp";
import appShare from "../assets/app-share.webp";
import cardBroken from "../assets/card-broken.jpg";
import cardFixed from "../assets/card-fixed.jpg";
import loading from "../assets/loading.webp";
import title from "../assets/title.webp";
import vitdirstat from "../assets/vitdirstat.webp";
import white from "../assets/white.jpg";
import whiteFixed from "../assets/white-fixed.jpg";

export const pictures = {
  "app-connect": appConnect,
  "app-on": appOn,
  "app-out": appOut,
  "app-qr": appQr,
  "app-share": appShare,
  "card-broken": cardBroken,
  "card-fixed": cardFixed,
  loading,
  title,
  vitdirstat,
  white,
  "white-fixed": whiteFixed,
} satisfies Record<string, ImageMetadata>;

export type ScreenName = keyof typeof pictures | "play";
