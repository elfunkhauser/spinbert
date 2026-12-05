# ADR-009 — Legacy trainer control

Decision for TIW-144, 2026-11-24. Keep standard FTMS control as the first choice. A rider with a legacy trainer can already use its standard Cycling Power or CSC measurements for a guided ride.

| Candidate | Coverage and evidence | Documentation and risk | Needed donor |
| --- | --- | --- | --- |
| Tacx FE-C over BLE | Garmin lists this transport for the NEO 2T and Flow Smart, which lack FTMS in its model table. | The table identifies the transport. It does not establish redistribution rights or how to confirm ownership, command completion and Stop on each firmware. Garmin offers developer contact for nonstandard functions. | Borrow a NEO 2T or Flow Smart and record the actual service inventory. [Garmin protocol matrix](https://developer.garmin.com/tacx-trainer/overview/) |
| Wahoo legacy control | Some early KICKRs and SNAPs expose a custom control characteristic under Cycling Power. A SNAP owner published a GATT inventory. Later KICKRs gained FTMS in firmware. | An owner capture demonstrates a characteristic, not a licensed implementation specification. Confirm the model's control, response and disconnect behavior with Wahoo before committing to support. | Borrow the friend's KICKR if it remains legacy-only, or a SNAP with a documented revision. [SNAP inventory](https://github.com/dvmarinoff/Auuki/issues/50) · [KICKR firmware](https://support.wahoofitness.com/hc/en-us/articles/360000219840-KICKR-v4-2018-Firmware-Release-Notes) |

Investigate Tacx first if a NEO 2T or Flow owner needs ERG and offers a loan. Prioritize Wahoo instead if the friend's KICKR reproduces that gap. Neither adapter has implementation approval.

Before starting, record rider demand, donor model and firmware, sanitized GATT inventory, a permitted reference and a documented licensing decision. Confirm that the standard path cannot satisfy the rider. Require a testable way to detect rejected requests, lost control, timeout and Stop. Keep vendor bytes and responses in one native adapter and route validated commands through the existing dispatch owner. Qualify stale callbacks and competing requests with a fake transport, then confirm ERG and Stop under pedalling on the donor. If a release or response cannot be confirmed, retain guided telemetry only.
