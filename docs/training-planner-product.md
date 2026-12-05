# Fitbert: separate training planner

Draft, 2026-11-11, scope updated 2026-12-02. Spinbert and Fitbert, the training planner, are separate apps. Fitbert may be a website. It can use activities from other sources and has its own roadmap and [repository](https://github.com/elfunkhauser/fitbert). Either app can act as an integration of the other.

| App | Owns |
| --- | --- |
| Spinbert | Trainer and sensor connections, indoor workouts, recording, and cycling analytics: ride analysis, FIT activity import, effective-dated FTP and zones, per-ride metrics, aerobic decoupling, and load and best-effort trends. Cycling only; an optional fitness and form chart is labeled as cycling-only. |
| Fitbert | Goals, availability, planned sessions and their calendar, plan generation, adaptation, optional ML and an optional coach. |

## First exchange between the apps

1. In Fitbert, export a scheduled indoor workout as FIT Workout or ZWO. In Spinbert, import it through the existing workout flow, review the preview, and start it when ready.
2. After the ride, export the recorded activity from Spinbert as FIT Activity. Fitbert imports it and lets you match it to the scheduled session. Use explicit matching in the first version, since a file may lack a shared session identifier.
3. Verify the exchange in both directions with actual files before adding one-click transfer. Check workout target and interval conversion, ride metrics, and duplicate activity imports.

Use file exchange for the first version. It works offline, keeps each app in charge of its own storage, and gives the user control over what they share. Once the flow is useful, evaluate opening a workout directly in Spinbert or sending a saved ride to Fitbert. Any direct connection needs its own consent, error handling, and compatibility review. Avoid a shared live database between the apps. Each app can use the same interchange library if both need it.

## Fitbert roadmap

| Order | Deliverable |
| --- | --- |
| 1. Calendar and exchange | Show scheduled sessions and the rides completed in Spinbert in one calendar. |
| 2. Plan generation | Create a plan from goals, available days, and a weekly time budget. Use rules with visible constraints and explanations. |
| 3. Adaptation | Compare planned and completed sessions and propose changes that the athlete can accept, reject, or undo. |
| 4. Optional ML | Pick a specific task and compare a model against the existing rules with permitted data. Proceed if it improves the result. |
| 5. Optional coach | Explain decisions using Fitbert's recorded rationale. Trainer control belongs to Spinbert. |

A first release can stop at history, a simple calendar, and workout exchange. Plan generation, adaptation, ML, and the coach can follow as distinct decisions.

## Backlog decisions — 2026-12-02

- Spinbert keeps cycling analytics under TIW-181. Running and multi-sport history are out of scope; TIW-74 was cancelled.
- The former Stages 6–9 (TIW-13 to TIW-16 and their sub-tickets) moved to the Fitbert backlog.
- TIW-182 decides how the two apps work together. Start with the file exchange above unless that decision says otherwise.
- Strava upload stays in Spinbert. Other vendor integrations stay parked under TIW-136.
