# Screen recorder

Records an app's screen and sound to the Vita's memory card as H.264 video, and turns the recording into an MP4 on a computer. It is made for long playthroughs that a video model checks afterwards, so it counts everything it loses.

The recorder is a module, `recorder_app.suprx`, that an app ships and loads itself. It does nothing until it finds a request file. Nothing goes under `ur0:tai`, and no other app is needed.

## Recording

Open the app on the Vita, then run these on a computer with Node 24, ffmpeg and dotagents' `bin/vita.mts`:

```sh
node record.mts start --name run-1       # returns once the recording runs
node record.mts status                   # loss counters, updated every 5 seconds
node record.mts stop                     # returns once the file is closed
node record.mts pull run-1 ~/recordings
node record.mts convert ~/recordings/run-1
```

`convert` writes `run-1.mp4` and `run-1.json`, prints every loss it found, and exits with 1 if there was one. The MP4 has all the sound on its first audio track, then one track for each sound port the app used, so voices can be heard without the music. `check` reads a recording and reports losses without converting it.

| Option of `start` | Effect |
| --- | --- |
| `--size 480x272` | Picture size, in multiples of 16. The size the encoder can keep up with depends on the app's picture rate, see below. |
| `--rate 30` | Takes every second picture of a 60-a-second app. The pictures it leaves out count as a loss. |
| `--bits 2500000` | Video bits a second at 60 pictures a second. |
| `--cpu any` | Lets the recorder run on every CPU the app may use. By default it stays on CPU 0, away from the sound threads that many games keep on CPU 1 and 2. |
| `--wait 120` | Leaves the request for an app that opens in the next 120 seconds. |

**Long recordings.** The recorder starts a new part about every 128 MB, or 8 minutes, and makes sure everything is on the card every 10 seconds. If the app crashes, only the last seconds are missing, and `convert` reads the rest. `status` is one small read over FTP, and 16 of them in under 4 minutes cost no picture. The recorder stops by itself when the card has less than 512 MB left. `pull` refuses a copy of more than 10 minutes unless it gets `--slow-ok`. Instead, copy `data/screen-recorder/recordings/<name>` over USB and convert that folder.

**Matching a log.** The JSON report gives `zeroIsProcessTimeUs`. Add it to a time in the MP4 to get the app's `sceKernelGetProcessTimeWide` at that moment.

## Adding it to an app

1. Put `recorder_app.suprx` in the app's folder.
2. Load it at the start of `main`, in debug builds only: `sceKernelLoadStartModule("app0:recorder_app.suprx", 0, NULL, 0, NULL, NULL);`
3. Leave 8 MB of video memory free. With vitaGL, pass `8 * 1024 * 1024` as the `cdram_threshold` of `vglInitWithCustomThreshold`, because `vglInitExtended` takes all of it. The recorder also needs 4 MB of ordinary memory while it records.

The app must be able to write to `ux0:data`.

## How it works

- **Pictures.** The module hooks the app's calls to `sceDisplaySetFrameBuf`, so it knows every picture the app hands over. At the refresh where a picture reaches the screen, the Vita's hardware scales and converts it, and the hardware encoder codes it. While the app keeps showing the same picture, a repeat is taken twice a second.
- **Sound.** The module hooks the app's calls to `sceAudioOutOutput` and codes each buffer as 4-bit IMA ADPCM, one track for each port.
- **Clock.** Pictures and sound both carry the app's process time.
- **Losses.** Every record has a number, every picture has a number and the refresh it was shown at, and the device counts the app's calls (`flips`), missed refreshes, late encodes, refused writes and pauses. `convert` and `check` compare all of them. `replaced` is not a loss: the app handed over two pictures within one refresh, so the first never reached the screen.

`device/pack.h` describes the file format.

## Limits

The encoder sets the limit. A picture has to be coded before the next one arrives, which gives it 16.7 ms at 60 pictures a second and 33.4 ms at 30. Measured with Recorder Test on 2026-12-19:

| Size | Time for one picture | App at 60 a second | App at 30 a second |
| --- | --- | --- | --- |
| 480x272 | 14.3 ms, 17.1 at worst | no loss in 13,323 pictures (3.7 minutes) | not tested, but has more time |
| 640x368 | 22.1 ms, 24.1 at worst | loses a third | no loss in 680 pictures (23 seconds) |

In Ghost Trick's debug build, across a chapter load:

| Art | Size | Result |
| --- | --- | --- |
| Remastered, 60 a second | 480x272 | no loss in 10,117 pictures (170 seconds) |
| DS, 30 a second | 640x368 | no loss in 4,103 pictures (137 seconds), 30.7 ms at worst |

An app that is meant to run at 30 pictures a second may hand over more. Compare `flips` in `status` with the time recorded before you choose 640x368.

- **Busy CPUs.** A thread at priority 64 that works for long without a pause holds up the recorder on the same CPU. With CPU 1 and 2 blocked for 400 ms at a time, the recorder lost pictures with `--cpu any` and none on CPU 0. An app should keep such threads off CPU 0. The recorder itself uses about 1.1 ms of CPU time for each picture.
- **Longest recording.** Ghost Trick's whole route, 8 hours and 50 minutes at 480x272, lost 3 of 1,868,266 pictures on `--cpu any`. The game was setting up its music decoder on the encoder's CPU at that moment. No run that long has been made on CPU 0.
- **Space.** Both sizes wrote about 0.26 MB a second, or just under 1 GB an hour. The whole route took 6.6 GB.
- **Sync.** Over a 10.5-minute recording, beeps stayed within 0.3 ms of a fixed offset from the app's own log. The converter assumes a buffer starts to play at most 22 ms after the app hands it over. That figure comes from Ghost Trick, so the true offset in another app may differ.
- **Card stalls.** The 4 MB buffer holds about 15 seconds. The longest write in 10.5 minutes took 0.32 seconds, in an app that loads nothing itself.
- **Sleep and the home screen.** The recorder is written to reopen its file after the Vita sleeps, and counts a visit to the home screen as a pause. Neither has been tested.
- **App rights.** Tested in an unsafe app with 0, 29, 77 and 109 MB of extra memory, and in a safe one with 109 MB. The system refuses the plain encoder library to a safe app, so the recorder loads the MP4 recorder library there.
- **Late modules.** Pictures and sound from a module that the app loads after `recorder_app.suprx` are not recorded. A sound port the app opens later is.
- **Commercial games.** They don't load the module, so they can't be recorded.

## Building and testing

`~/.dotagents/bin/mac-run ./build.sh` builds the module and the Recorder Test app (`TVIT00015`). `node --test test/*.test.mts` runs the tests that need no Vita.

Recorder Test draws a numbered picture at every refresh and beeps on two sound ports. To check a build on the Vita, install `build/recorder-test.vpk`, then:

```sh
node record.mts test --seconds 90        # opens the app; --rate 30 draws 30 pictures a second
node record.mts start --name check-1
node record.mts stop
node record.mts pull check-1 /tmp
~/.dotagents/bin/vita get ux0:/data/screen-recorder/test.log /tmp/test.log
node record.mts test-check /tmp/check-1 /tmp/test.log
```

`test-check` reads the number out of every picture, so it finds a lost one even if the counters missed it.

## Sources

VitaSDK has the encoder's symbols but no header. The structures in `device/avcenc.h` were worked out from [VegPlayer](https://github.com/HarommelRabbid/VegPlayer), [Vita-MP4-Recorder](https://github.com/Rinnegatamante/Vita-MP4-Recorder) and the psp2 reimplementation by shoui520. No code from them is included.
