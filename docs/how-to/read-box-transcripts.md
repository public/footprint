# Read transcripts from boxes and cloud sessions

An agent in a box or a cloud session works in a path that doesn't exist here
(`/workspace/app`). `fp mine sessions --map-path /workspace/app=/home/me/src/app`
(repeatable) reads the transcripts' paths under the first as under the second. When
a session's working directory is in no checkout (a box's `/workspace`, above its
checkout), its repository is the mapped one its records name most. A harness's
stream (`claude -p --output-format stream-json`) has no prompt record: such a session
is one task, from its first record.
