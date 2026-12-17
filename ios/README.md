# Meetily iPhone Companion

Open MeetilyCompanion.xcodeproj in Xcode 15 or later on macOS. Select a signing team, use a unique bundle identifier if Xcode requires one, and run the MeetilyCompanion target on an iPhone with iOS 17 or later. The iPhone language must support on-device Apple Speech recognition to transcribe audio. This app captures the microphone.

1. Create a meeting, record with the microphone, and stop recording. Tap **Transcribe Recording** to process the audio on device, then review the transcript.
2. Enter the full HTTPS OpenAI-compatible chat completions URL, model name, and API key if your endpoint requires one. Tap **Generate Summary** and confirm sending the transcript to that endpoint. The API key stays in memory for the current meeting screen.
3. Tap **Prepare Desktop Transfer**, then **Share Meetily Summary**. Transfer the .meetily file using a destination available on both devices, such as a Files provider. In Meetily on desktop, select **Import Meetily Summary** on the home screen and open the file.

The transfer carries a meeting ID, title, date, revision timestamp, and summary. Older and repeated files leave the saved summary in place. Importing a newer summary prompts before replacing desktop edits. Audio and transcripts stay on the iPhone. The transfer is initiated manually and goes from iPhone to desktop.
