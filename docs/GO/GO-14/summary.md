# GO-14 spike summary

Generated 2026-12-03T07:52:46Z (label: Live). Envoy image: `envoyproxy/envoy@sha256:57e14a549d7bd43c8d3f6d03e8cfa653e037d4b38e133acd9b54f38c524401b4`.

| Step | Result | Note | Evidence |
| --- | --- | --- | --- |
| S1 | PASS | Envoy (1, 39, 1), guard=true, ecds_slot=True, tap=True | `S1.json`, `S1.log` |
| S2 | PASS | graft ran on guarded route only: guarded=True, unguarded_clean=True, counter_delta=3/3 | `S2.json`, `S2.log` |
| S3 | PASS | allow=true: applied+forwarded once; allow=false: applied+forwarded once; allow=omit: applied+forwarded once | `S3.json`, `S3.log` |
| S4 | PASS | post_content_length=ok; post_chunked_3x1KiB=ok; post_no_body=ok | `S4.json`, `S4.log` |
| S5 | PASS | down=h1/up=h1:ok \| down=h1/up=h2:ok \| down=h2/up=h1:ok \| down=h2/up=h2:ok | `S5.json`, `S5.log` |
| S6 | PASS | no_restart=True; behavior v1=True v2=True back=True; config_dump latency: passthrough (baseline)=0.171s, probe v1=0.168s, probe v2=0.177s, back to passthrough=0.168s | `S6.json`, `S6.log` |
| S10 | PASS | buffered: cumulative (body_size equals buffer length and grows per call); streaming: cumulative (body_size equals buffer length and grows per call) | `S10.json`, `S10.log` |

Results are verification evidence from this run only. `docs/GO/STATUS.md` is updated by hand.
