# Spinbert

Account-free indoor cycling training: riding, recording and analysing workouts on a smart trainer.

## Language

### Workouts

**Workout cue**:
A short text shown to the rider at a set time offset within a workout interval.
_Avoid_: textevent, message, prompt

### Speed

**Virtual speed**:
Speed calculated from the rider's power, body weight and gradient with a fixed bike and road model, as indoor cycling apps show it.
_Avoid_: simulated speed, game speed

**Trainer speed**:
The speed value a connected trainer or wheel sensor reports, usually derived from flywheel or wheel rotation.
_Avoid_: real speed, measured speed

### Fitness testing

**FTP test**:
A built-in workout whose recorded effort yields a suggested FTP for the rider to accept or ignore.
_Avoid_: fitness assessment, FTP estimate (for the workout itself)

**Ramp test**:
The default **FTP test**: steadily rising one-minute steps until exhaustion, scored from the best minute.
_Avoid_: MAP test, step test

**20-minute test**:
An optional **FTP test** in which the rider holds the highest steady power they can for 20 minutes, scored from that average.
_Avoid_: FTP test (as a synonym), time trial
