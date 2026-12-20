---
name: video-editing
description: Probe, thumbnail, and convert media with the ffmpeg bridge tools
---
# Video editing workflow

1. `video_probe` the input first: duration, streams, codecs, resolution. Never guess parameters blind.
2. Make a `video_thumbnail` at a representative timestamp (e.g. 10% of duration) when the user needs to identify content.
3. Convert with `media_convert`, writing to a **new** output path inside the write roots; keep the original untouched.
   - Downscale: `extra_args: ["-vf", "scale=1280:-2", "-c:a", "copy"]`
   - Extract audio: `extra_args: ["-vn", "-c:a", "libmp3lame", "-q:a", "2"]` with an `.mp3` output
   - Tighten size: `extra_args: ["-c:v", "libx264", "-crf", "28", "-preset", "veryfast", "-c:a", "aac"]`
4. Verify the output with `video_probe` + `file_stat` (size > 0, plausible duration) and report before/after sizes.
5. Long renders: use `start_process` with an ffmpeg command and poll `read_process_output` instead of one blocking call.
6. Only process media the user owns or has rights to edit.
