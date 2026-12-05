// Generated from Rust DTOs. Run cargo test -p training-desktop generate_bindings.
export const savedRidePageSize = 50;
export const workoutLibraryPageSize = 20;
export const maxWorkoutNameChars = 120;
export const controlEventPageSize = 50;
export const controlProcedurePageSize = 50;
export const workoutContextPageSize = 20;
export type SeenInterval = { executionId: string, revision: string, ordinal: number, };
export type PhoneCommand = { "kind": "pause", seenRide: string, } | { "kind": "resume", seenRide: string, } | { "kind": "power", delta: -10 | -5 | 5 | 10, seenTarget: number, } | { "kind": "next_interval", seenInterval: SeenInterval, };
export type PhoneWorkout = { name: string, interval: string, seenInterval: SeenInterval, totalIntervals: number, nextInterval: string | null, remainingMs: number | null, remainingMm: number | null, progress: number | null, finishRamp: boolean, canAdvance: boolean, };
export type LaptopState = { "kind": "local" } | { "kind": "pairing" } | { "kind": "remote", laptop: string, connected: boolean, status: PhoneStatus | null, error: string | null, };
export type LaptopMode = "enter" | "leave" | "forget";
export type PhoneStatus = { ageMs: number, rideId: string | null, rideState: string, activeMs: string, watts: number | null, heartRate: number | null, prescribedWatts: number | null, trainerWatts: number | null, workout: PhoneWorkout | null, error: string | null, };
export type PhoneResult = { "kind": "ok" } | { "kind": "refused", reason: string, };
export type PhoneRequest = { id: string, command: PhoneCommand, };
export type PhoneSettings = { enabled: boolean, connected: boolean, lockStateUnavailable: boolean, address: string | null, qrSvg: string | null, qrExpired: boolean, phone: string | null, error: string | null, };
export type PhoneRemoteChange = "enable" | "disable" | "forget" | "pair";
export type ClickSide = "left" | "right";
export type InputButton = "left" | "up" | "right" | "down" | "plus" | "minus" | "a" | "b" | "y" | "z";
export type InputEvent = { "kind": "ready", deviceIds: [string | null, string], } | { "kind": "side_connected", side: ClickSide, } | { "kind": "side_input", side: ClickSide, } | { "kind": "left_unavailable", disconnected: boolean, } | { "kind": "button", button: InputButton, receivedAtMs: string, } | { "kind": "disconnected", message: string, };
export type ControlHistoryOffsets = { events: number, procedures: number, workouts: number, };
export type HistoricalBaseline = { deviceId: string, generation: string, state: string, ready: boolean, requested: string | null, acknowledged: string | null, pending: string | null, queued: string | null, stopRequired: boolean, };
export type HistoricalEventDetail = { "kind": "request", deviceId: string, generation: string, command: string, } | { "kind": "workout", executionId: string, description: string, } | { "kind": "binding", executionId: string, deviceId: string, generation: string, };
export type HistoricalEvent = { sequence: string, elapsedMs: string, detail: HistoricalEventDetail, };
export type HistoricalReceipt = { kind: string, receivedUtcMs: string, observedUtcMs: string, byteLength: string, prefixHex: string, };
export type HistoricalProcedure = { deviceId: string, generation: string, operation: string, command: string, origin: ProcedureOrigin, issuedUtcMs: string, beforeRecording: boolean, activityElapsedMs: string, nativeWrite: string, transportObservedUtcMs: string | null, conclusion: string, concludedUtcMs: string | null, receiptTracking: boolean, receipts: Array<HistoricalReceipt>, omittedReceiptsAtLeast: number | null, };
export type HistoricalWorkoutRef = { executionId: string, name: string, preparedUtcMs: string, };
export type ControlHistoryPage = { baseline: HistoricalBaseline | null, events: Array<HistoricalEvent>, procedures: Array<HistoricalProcedure>, workouts: Array<HistoricalWorkoutRef>, };
export type ProcedureOrigin = { "kind": "manual" } | { "kind": "workout", execution_id: string, ordinal: number | null, } | { "kind": "cleanup", execution_id: string | null, };
export type SavedWorkoutPlan = { executionId: string, preparedUtcMs: string, activationRecorded: boolean, name: string, settings: SettingsDocument, mode: WorkoutMode, heartRateMode: boolean, recipe: WorkoutPreview, intervals: Array<WorkoutIntervalStatus>, sequence: Array<number>, erg: ErgPreview | null, };
export type ConversionNotice = { field: string, message: string, stepId: string | null, occurrence: number | null,
/**
 * Power error only, at the stated athlete snapshot. Other losses use explicit units in the message.
 */
maximumErrorMilliwatts: number | null, };
export type WorkoutFileDirection = "import" | "export";
export type WorkoutFileFormat = "zwo" | "fit";
export type WorkoutFileExport = { "format": "zwo", } | { "format": "fit", rampIntervalMs: number, };
export type WorkoutFilePreview = { id: string, direction: WorkoutFileDirection, format: WorkoutFileFormat, name: string, filename: string, ftpWatts: number | null, sequence: string, workout: WorkoutPreview, notices: Array<ConversionNotice>, };
export type WorkoutFileResult = { "kind": "cancelled" } | { "kind": "imported", name: string, } | { "kind": "exported", filename: string, };
export type WorkoutSelection = { stepId: string, choice: ErgChoiceDocument, };
export type PrepareWorkout = { workoutId: string, executionId: string, activityId: string, erg: boolean, heartRate: boolean, selections: Array<WorkoutSelection>, };
export type WorkoutPreparation = { executionId: string, activityId: string, preparedAtUtcMs: string, settings: SettingsDocument, name: string, mode: WorkoutMode, totalIntervals: number, intervals: Array<WorkoutIntervalStatus>, erg: ErgPreview | null, approximationRequired: boolean, };
export type WorkoutCommand = { "kind": "pause", } | { "kind": "stop", } | { "kind": "resume", execution_id: string, revision: string, } | { "kind": "next", seen_interval?: number, execution_id: string, revision: string, };
export type WorkoutRunState = { "kind": "running" } | { "kind": "paused", reason: string, requiresResume: boolean, } | { "kind": "completed" } | { "kind": "stopped" };
export type WorkoutMode = "guidance" | "erg";
export type WorkoutEnding = { "kind": "time", milliseconds: string, } | { "kind": "distance", millimetres: string, } | { "kind": "manual" };
export type WorkoutTargetStatus = { "kind": "open" } | { "kind": "power", lower_watts: number, upper_watts: number, setpoint_watts: number, } | { "kind": "heart_rate", lower_bpm: number, upper_bpm: number, } | { "kind": "ramp", from_watts: number, to_watts: number, setpoint_watts: number, };
export type WorkoutIntervalStatus = { stepId: string, name: string, notes: string, ending: WorkoutEnding, target: WorkoutTargetStatus, cadence: BandDocument | null, cues: Array<string>, };
export type WorkoutStatus = { executionId: string, activityId: string, recordingStartActiveMs: string, rampTest: boolean, canFinishRamp: boolean, twentyMinuteTest: boolean, testBlockAverageWatts: number | null, plannedDurationMs: string | null, revision: string, name: string, state: WorkoutRunState, mode: WorkoutMode, ordinal: number | null, totalIntervals: number, activeMs: string, stepElapsedMs: string, activeCues: Array<string>, distanceMm: string, calculatedDistance: boolean, overrideWatts: number | null, interval: WorkoutIntervalStatus | null, };
export type WorkoutIntervalPreview = { id: string, label: string, prescription: PrescriptionDocument, name: string, ending: string, target: string, };
export type WorkoutPreview = { occurrences: string, timedMs: string, distanceMm: string, manualSteps: string, intervals: Array<WorkoutIntervalPreview>,
/**
 * Zero-based indices into the authored intervals, in riding order.
 */
sequence: Array<number>, };
export type WorkoutType = "VO2max" | "Threshold" | "Sweet Spot" | "Endurance" | "Test";
export type BuiltInWorkout<T> = { workoutType: WorkoutType, heartRateZoneCount: number | null, document: T, preview: WorkoutPreview, };
export type ErgChoiceDocument = "midpoint" | { "manual_milliwatts": number };
export type CommandPowerPreview = { requestedMilliwatts: number, commandWatts: number, errorMilliwatts: number, };
export type PointPowerPreview = { stepId: string, resolvedBandMilliwatts: BandDocument, choice: ErgChoiceDocument, power: CommandPowerPreview, outsideAuthoredBand: boolean, };
export type RampPowerPreview = { stepId: string, from: CommandPowerPreview, to: CommandPowerPreview, maximumErrorMilliwatts: number, };
export type StepPowerPreview = { "point": PointPowerPreview } | { "ramp": RampPowerPreview };
export type ErgPreview = { range: TargetPowerRange, steps: Array<StepPowerPreview>, maximumErrorMilliwatts: number, };
export type WorkoutListing = { id: string, name: string, };
export type WorkoutDocument = { header: HeaderDocument, nodes: Array<NodeDocument>, };
export type HeaderDocument = { version: number, id: string, name: string, sport: SportDocument, };
export type SportDocument = "cycling";
export type NodeDocument = { "step": StepDocument } | { "repeat": RepeatDocument };
export type RepeatDocument = { id: string, count: number, children: Array<NodeDocument>, };
export type StepDocument = { id: string, prescription: PrescriptionDocument, label: string, notes: string, cadenceRpm: BandDocument | null, cues: Array<CueDocument>, };
export type PrescriptionDocument = { "constant": ConstantDocument } | { "timed_power_ramp": RampDocument };
export type ConstantDocument = { end: EndDocument, target: TargetDocument, };
export type RampDocument = { durationMs: number, endpoints: EndpointsDocument, };
export type EndDocument = { "time_ms": number } | { "distance_mm": number } | "manual";
export type TargetDocument = "open" | { "power": PowerDocument } | { "heart_rate": HeartRateDocument };
export type PowerDocument = { "watts": BandDocument } | { "ftp_basis_points": BandDocument } | { "zone": string };
export type HeartRateDocument = { "bpm": BandDocument } | { "max_hr_basis_points": BandDocument } | { "zone": string };
export type EndpointsDocument = { "watts": RampEndpointsDocument } | { "ftp_basis_points": RampEndpointsDocument };
export type RampEndpointsDocument = { from: number, to: number, };
export type CueDocument = { timing: CueTimingDocument, text: string, };
export type CueTimingDocument = "entry" | { "at_ms": number };
export type BandDocument = { lower: number, upper: number, };
export type ZoneBandDocument = { "kind": "absolute" } & BandDocument | { "kind": "relative_basis_points" } & BandDocument;
export type ZoneDocument = { id: string, band: ZoneBandDocument, };
export type SettingsDocument = { version: number, revision: string,
/**
 * Decimal string: preserve full SQLite i64 precision through JavaScript.
 */
effectiveUtcMs: string, ftpWatts: number | null, bodyWeightKg: number | null, maximumHeartRateBpm: number | null, powerZones: Array<ZoneDocument>, heartRateZones: Array<ZoneDocument>, };
export type DashboardSection = "liveMetrics" | "workoutProgress" | "activityRecording" | "trainer" | "equipment";
export type WorkoutPlacement = "main" | "rightColumn";
export type DashboardMetric = "heart_rate" | "cadence" | "speed" | "distance" | "ride_time" | "percent_ftp" | "avg_power" | "avg_heart_rate" | "avg_cadence" | "work_kj";
export type ActivityExportFormat = "fit" | "tcx" | "csv";
export type ActivityExportResult = { "kind": "cancelled" } | { "kind": "saved", filename: string, warnings: Array<string>, };
export type StravaStatus = { configured: boolean, reachable: boolean, connected: boolean, automatic: boolean, uploadsAvailable: boolean, pending: number, message: string | null, };
export type StorageTransferResult = { "kind": "cancelled" } | { "kind": "saved", filename: string, } | { "kind": "restored", recoveryFile: string, reconnectRequired: boolean, };
export type SavedRide = { id: string, startUtcMs: string, state: string, elapsedMs: string, activeMs: string, interruptionReason: string | null, workoutId: string | null, };
export type SavedMetric = { metric: string, mean: number | null, coverageMs: string, missingActiveMs: string, estimated: boolean, sources: Array<string>, };
export type DistanceMethod = "device" | "speed_time" | "mixed" | "virtual_speed" | "mixed_virtual";
export type RampFtpEstimate = { ftpWatts: number, bestMinuteWatts: number, reachedCeiling: boolean, };
export type FtpTestResult = { "kind": "ramp" } & RampFtpEstimate | { "kind": "twenty_minute", ftpWatts: number, averageWatts: number, } | { "kind": "invalid", reason: string, };
export type SavedActivity = { ride: SavedRide, pausedMs: string, metrics: Array<SavedMetric>, workKj: number | null, distanceM: number | null, distanceCoverageMs: string, distanceMethod: DistanceMethod | null, distanceSources: Array<string>, rampFtpEstimate: FtpTestResult | null, };
export type SeriesBucket = { mean: number, coverageMs: string, estimated: boolean, };
export type RideSeries = { bucketMs: string, pauseSpans: Array<[string, string]>, power: Array<SeriesBucket | null>, heartRate: Array<SeriesBucket | null>, cadence: Array<SeriesBucket | null>, speed: Array<SeriesBucket | null>, };
export type ComparisonMetric = { mean: number, coverageMs: string, };
export type ComparisonValue<T, D> = { a: T, b: T, delta: D, };
export type RideComparison = { bucketMs: string, power: ComparisonValue<ComparisonMetric | null, number | null>, heartRate: ComparisonValue<ComparisonMetric | null, number | null>, cadence: ComparisonValue<ComparisonMetric | null, number | null>, speed: ComparisonValue<ComparisonMetric | null, number | null>, activeMs: ComparisonValue<string, string>, elapsedMs: ComparisonValue<string, string>, distanceM: ComparisonValue<number | null, number | null>, };
export type SavedComparison = { a: SavedActivity, b: SavedActivity, comparison: RideComparison, sameWorkout: boolean, };
export type WeekTotal = { startUtcMs: string, rideCount: number, activeMs: string, distanceM: number | null, distanceIncludesEstimated: boolean, ridesWithoutDistance: number, };
export type MetricSource = { deviceId: string, protocol: MeasurementProtocol, available: boolean, };
export type LiveMetric = { virtualSpeed: boolean, metric: string, value: number | null, estimated: boolean, distanceMethod: DistanceMethod | null, source: MetricSource | null, preferred: MetricSource | null, candidates: Array<MetricSource>, };
export type WheelSetting = { deviceId: string, circumferenceMm: number | null, wheelObserved: boolean, };
export type PauseReason = "system_sleep";
export type RideTotals = { avgPower: number | null, avgHeartRate: number | null, avgCadence: number | null, workKj: number | null, };
export type RecordingStatus = { virtualSpeed: boolean, virtualSpeedNeedsWeight: boolean, pauseReason: PauseReason | null, suspendObservationAvailable: boolean, wheelSettings: Array<WheelSetting>, sleepPrevention: string, activityId: string | null, state: string, elapsedMs: string, activeMs: string, confirmShortRide: boolean, persistedThroughMs: string, pendingFragments: number, pendingEvents: number, storage: string, error: string | null, recoveredActivities: number, rideTotals: RideTotals, threeSecondPower: number | null, metrics: Array<LiveMetric>, };
export type MeasurementProtocol = "ftms" | "heart_rate" | "cycling_power" | "csc";
export type SensorRole = "power" | "heart_rate" | "cadence" | "speed" | "distance";
export type SensorStatus = { deviceId: string, generation: string, connected: boolean, connecting: boolean, reconnectNotice: string | null, device: DeviceSummary | null, protocols: Array<MeasurementProtocol>, error: BleError | null, protocolErrors: string, reportedRoles: Array<SensorRole>, lastReceivedAtMs: string | null, };
export type BleError = "permission_denied" | "location_permission_denied" | "adapter_off" | "unavailable" | "timeout" | "device_not_found" | "device_limit_reached" | "unsupported" | "duplicate_control_characteristic" | "transport" | "overflow" | "identity_storage";
export type DeviceSummary = { id: string, name: string, rssi: number | null, simulated: boolean, advertisedProtocols: Array<MeasurementProtocol>, };
export type CharacteristicSummary = { service: string, characteristic: string, properties: string, };
export type ConnectionInfo = { device: DeviceSummary, powerSupported: boolean | null, featureBytes: Array<number> | null, featureError: string | null, firmware: string | null, model: string | null, manufacturer: string | null, supportedPowerRangeBytes: Array<number> | null, supportedInclinationRangeBytes: Array<number> | null, supportedResistanceRangeBytes: Array<number> | null, characteristics: Array<CharacteristicSummary>, measurementProtocols: Array<MeasurementProtocol>, };
export type ErrorCode = { "type": "bluetooth", "reason": BleError } | { "type": "protocol" } | { "type": "trainer_control" } | { "type": "storage" } | { "type": "integration" } | { "type": "internal" } | { "type": "cancelled" };
export type AppError = { code: ErrorCode, message: string, };
export type ConnectionDto = "disconnected" | "connecting" | "connected";
export type FreshnessDto = "missing" | "fresh" | "stale";
export type TrainerIntent = { "kind": "acquire" } | { "kind": "power", watts: number, } | { "kind": "resistance", tenths_level: number, } | { "kind": "inclination", tenths_percent: number, } | { "kind": "simulation", grade_hundredths_percent: number, } | { "kind": "start", target: TrainerCommand, } | { "kind": "stop" };
export type TrainerCommand = { "kind": "acquire" } | { "kind": "reset" } | { "kind": "power", watts: number, } | { "kind": "resistance", tenths_level: number, } | { "kind": "inclination", tenths_percent: number, } | { "kind": "simulation", wind_millimeters_per_second: number, grade_hundredths_percent: number, rolling_coefficient_ten_thousandths: number, wind_coefficient_hundredths: number, } | { "kind": "start" } | { "kind": "stop" } | { "kind": "pause" };
export type TargetPowerRange = { minimumWatts: number, maximumWatts: number, incrementWatts: number, };
export type SlopeRange = { minimumPercent: number, maximumPercent: number, incrementPercent: number, };
export type SlopeControl = { "kind": "inclination", range: SlopeRange, } | { "kind": "simulation", range: SlopeRange, } | { "kind": "unavailable", reason: string, };
export type ResistanceControl = { "kind": "available", minimum_level: number, maximum_level: number, increment_level: number, } | { "kind": "unavailable", reason: string, };
export type TrainerControl = { generation: string, nudgeBaseWatts: number | null, editRevision: string | null, ready: boolean, owned: boolean, canAcquire: boolean, confirmationRequired: boolean, controlFailed: boolean, warningOperation: string | null, stopNotice: string | null, pending: TrainerCommand | null, queued: TrainerCommand | null, requestedSetting: string | null, acknowledgedSetting: string | null, acknowledged: TrainerCommand | null, slopeControl: SlopeControl, simulationControl: SlopeControl, resistanceControl: ResistanceControl, stopRequired: boolean, ergStopRequired: boolean, powerRange: TargetPowerRange | null, message: string, };
export type DeviceInformation = { manufacturer: string | null, model: string | null, firmware: string | null, serialNumber: string | null, };
export type SnapshotDto = { generation: string, sequence: string, connection: ConnectionDto, freshness: FreshnessDto, device: DeviceSummary | null, deviceInformation: DeviceInformation | null, powerWatts: number | null, sampleReceivedAtMs: string | null, receivedPackets: string, diagnosticCount: string, error: AppError | null, latencyProbe: boolean, foregroundRecovery: string | null, recording: RecordingStatus | null, sensors: Array<SensorStatus>, workout: WorkoutStatus | null, trainerControl: TrainerControl | null, };
