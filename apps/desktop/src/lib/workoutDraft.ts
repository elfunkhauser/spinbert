import type { NodeDocument } from "../generated/bindings";

export function newStep(): NodeDocument {
  return { step: { id: crypto.randomUUID(), label: "", notes: "", cadenceRpm: null, cues: [],
    prescription: { constant: { end: { time_ms: 60_000 }, target: { power: { watts: { lower: 150, upper: 150 } } } } } } };
}
