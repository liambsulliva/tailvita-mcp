export type SceneId = "network" | "builds" | "fix" | "video" | "game" | "setup";

export interface Message {
  from: "you" | "agent";
  text: string;
}

export interface Scene {
  id: SceneId;
  title: string;
  text: string;
  chat: Message[];
}

export const scenes: Scene[] = [
  {
    id: "network",
    title: "Reach it from any network",
    text: "Tailscale links your agent to the Vita, so they don't have to share a Wi-Fi network.",
    chat: [
      { from: "you", text: "Continue my Ghost Trick save." },
      { from: "agent", text: "I pressed × and it's loading." },
    ],
  },
  {
    id: "builds",
    title: "Install and launch builds",
    text: "The agent sends your build to the Vita, opens it and presses the buttons to try it.",
    chat: [
      { from: "you", text: "Try the new VitDirStat build." },
      { from: "agent", text: "It's installed. I'm opening it now." },
      { from: "agent", text: "The scan works. It found 73.5 GB on ux0." },
    ],
  },
  {
    id: "fix",
    title: "See the bug, then fix it",
    text: "The agent takes a screenshot to find the problem, and another to check its fix.",
    chat: [
      { from: "you", text: "Something's missing from this card." },
      { from: "agent", text: "The time and place are blank. I'll fix it." },
      { from: "agent", text: "Fixed. The card shows both now." },
    ],
  },
  {
    id: "video",
    title: "Record video and let GPT review it",
    text: "Record the screen and sound of your own debug build, and GPT-6.3 Astra's /video-understanding skill finds the moment that looks wrong.",
    chat: [
      {
        from: "you",
        text: "/video-understanding Does anything flicker in this clip?",
      },
      {
        from: "agent",
        text: "Yes. At 17:54 the screen turns white for one frame.",
      },
    ],
  },
  {
    id: "game",
    title: "Stay connected during a game",
    text: "The service runs beside your game, and comes back in about 25 seconds if a large game closes it.",
    chat: [
      { from: "you", text: "How is my game going?" },
      {
        from: "agent",
        text: "You're in the junkyard, minutes before Lynne dies.",
      },
    ],
  },
  {
    id: "setup",
    title: "Set it up on the Vita",
    text: "Scan a QR code to sign in, then turn on sharing. The app can install VitaCompanion for you and opens the computer steps on your phone. Anyone on your Wi-Fi can control the Vita while VitaCompanion is installed.",
    chat: [],
  },
];
