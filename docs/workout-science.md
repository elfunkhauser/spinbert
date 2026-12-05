# Built-in cycling workouts

## Virtual speed

Virtual speed estimates steady-state road speed from selected instantaneous power, athlete body weight and grade. It is separate from Trainer speed, which reflects trainer/flywheel or wheel rotation and can vary with gearing at the same power. The implementation is `training-core::virtual_speed::speed_mps`; live recording, distance and FIT share its result.

For positive power, solve `P = v × [m × g × (Crr × cos(atan(grade)) + sin(atan(grade))) + 0.5 × rho × CdA × v²]`. Here `m` is rider weight plus a fixed **9 kg** bike, `g = 9.81 m/s²`, `Crr = 0.005`, air density `rho = 1.225 kg/m³`, and `CdA = 0.32 m²`. Grade is a fraction (0.05 = 5%). The fixed aerodynamic area is rounded from Steve Gribble's road-position defaults, drag coefficient 0.63 × frontal area 5.4788 ft² (about 0.509 m²). The core uses 64 bisection steps on 0–40 m/s. At 200 W and 75 kg, the model gives about 33.74 km/h on the flat, 14.82 km/h at +5%, and 57.27 km/h at −5%.

These are engineering assumptions, not an individualized outdoor-speed prediction or a reproduction of another app's proprietary model. There is no wind, drafting, acceleration, drivetrain loss, configurable bike/position, or downhill coasting. Zero/negative power gives zero speed even downhill. Invalid/nonfinite inputs give zero; speed is capped at 40 m/s (144 km/h). Missing body weight uses Trainer speed with a visible hint; missing power leaves a gap. Simulation uses acknowledged trainer grade; ERG and free ride use zero grade. Existing freshness and active-time rules bound distance coverage.

Background sources distinguish flywheel speed from power-based virtual speed and describe the factors in virtual riding; the explicit equation and fixed constants above define Spinbert's model:

- [Wahoo: speed and indoor training](https://support.wahoofitness.com/hc/en-us/articles/4405896793490)
- [ROUVY: virtual riding speed](https://support.rouvy.com/hc/en-us/articles/360020784637)
- [Zwift Insider: how Zwift calculates speed](https://zwiftinsider.com/how-does-zwift-calculate-my-speed)
- [Steve Gribble: cycling power versus speed](https://www.gribble.org/cycling/power_v_speed.html)

See [source selection](source-selection.md#virtual--trainer-speed--tiw-180) for preference, distance, raw trainer sample retention and saved-history rules.

## Workout targets

The interval workouts scale power targets to the rider's current functional threshold power (FTP). Both FTP tests can be ridden without a prior FTP. A percentage can reproduce an external workload. Riders at the same percentage may reach different heart rates and oxygen uptake.

## Norwegian 4×4

Ride four 4-minute efforts at 106–110% FTP with 3 minutes at 55% between efforts. Helgerud et al. studied running at 90–95% of maximum heart rate with active recovery at about 70% of maximum heart rate. On the bike, the power band is a starting point near the lower end of Coggan's VO₂max zone. Check heart rate later in each effort, after it has had time to rise. Adjust power to finish all four. The trial supplies no universal conversion from heart rate to watts. [Helgerud et al., 2007](https://pubmed.ncbi.nlm.nih.gov/17414804/) · [Coggan's power levels](https://www.trainingpeaks.com/blog/power-training-levels/)

## Rønnestad 30/15

Ride three sets of 13 × 30 seconds at 120% FTP, with 15 seconds at 60% between efforts and 3 minutes at 60% between sets. Each set lasts 9½ minutes. The elite cyclists in the trial chose the highest average work power they could sustain across the session. They averaged 94 ± 3% of peak aerobic power and recovered at half their work power. TrainerDay lists a rider-authored 3 × 13 session at 120% FTP. Spinbert uses that practical starting point. The study did not prescribe an FTP percentage. [Rønnestad et al., methods and Table 1](https://doi.org/10.1111/sms.13627) · [TrainerDay workout targets](https://app.trainerday.com/workouts/ronnestad-3x13x30-15)

## Threshold 2×20

Ride 2 × 20 minutes at 95–100% FTP with 5 minutes at 55% between efforts. Both blocks fall inside Coggan's threshold level (91–105%). Zwift also prescribes 2 × 20 for sustained threshold work. Five minutes of recovery is a programming choice. [Coggan](https://www.trainingpeaks.com/blog/power-training-levels/) · [Zwift threshold workouts](https://www.zwift.com/uk/news/33613-best-zwift-workouts-to-improve-your-ftp-functional-threshold-power)

## Sweet Spot 3×12

Ride 3 × 12 minutes at 88–93% FTP with 5 minutes at 55% between efforts. This accumulates 36 minutes inside TrainerRoad's 88–94% sweet spot range. The number and length of the repetitions are coaching choices. [TrainerRoad power zones](https://support.trainerroad.com/hc/trainerroad-support/articles/115005942786-understanding-power-zones)

## Over-unders

In each of three sets, alternate 2 minutes at 95% FTP with 1 minute at 105%, four times. Recover for 5 minutes at 55% between sets. Small excursions across threshold let the rider practise settling back into a sustained effort. The exact ratio and power targets vary across published workouts. [TrainerRoad over-under workouts](https://www.trainerroad.com/blog/over-under-intervals-the-science-behind-them-and-tips-for-success/)

## Tempo 2×30

Ride 2 × 30 minutes at 80–85% FTP with 5 minutes at 60% between efforts. The work sits inside Coggan's 76–90% tempo band. Splitting the hour gives the rider an easier interval between sustained efforts. [Coggan](https://www.trainingpeaks.com/blog/power-training-levels/)

## Endurance Z2 60 and 90

Ride 50 or 80 minutes at 65–70% FTP. Five minutes each of warm-up and cool-down bring the totals to 60 or 90 minutes. Both rides use the middle of Coggan's 56–75% endurance zone. Power alone cannot locate an individual's first lactate threshold. [Coggan](https://www.trainingpeaks.com/blog/power-training-levels/)

## Warm-up and cool-down

The interval workouts open with 10 minutes rising from 50 to 75% FTP. The endurance rides open with 5 minutes rising from 50 to 65%. Both finish with 5 minutes easing from 60 to 45%. These progressions move between recovery and endurance intensity. Their exact lengths and endpoints are practical defaults. For the test, repeat the same warm-up each time to improve comparability. [Coggan](https://www.trainingpeaks.com/blog/power-training-levels/) · [TrainerRoad ramp FAQ](https://support.trainerroad.com/hc/trainerroad-support/articles/360006903031-ramp-test-faqs)

## FTP ramp test

| Protocol | Start and progression | Endpoint and estimate |
| --- | --- | --- |
| Zwift | Standard ramp starts at 100 W and adds 20 W each minute. Lite uses smaller 10 W steps. | Ride until unable to pedal. Zwift uses 75% of the best minute. [Zwift](https://www.zwift.com/uk/news/33613-best-zwift-workouts-to-improve-your-ftp-functional-threshold-power) · [Standard and Lite protocols](https://www.zwift.com/eu/news/32912-how-to-measure-your-cycling-fitness-effectively) · [Recorded standard targets](https://forums.zwift.com/t/wattage-freezes/205783) |
| TrainerRoad | Five-minute warm-up scaled to previous or predicted FTP, then one-minute steps rising by 6% of FTP. Riders report warm-up at 46% and first step at 52%. | Stop pedalling or pause to enter recovery. The app uses 75% of the best minute and may adjust for overshooting. [Protocol](https://www.trainerroad.com/faq) · [Rider observations](https://www.trainerroad.com/forum/t/has-there-been-a-change-to-ramp-rate-on-the-ramp-test/37284) · [Stopping and scoring](https://support.trainerroad.com/hc/trainerroad-support/articles/360003910912-how-to-test-with-the-ramp-test) |
| Wahoo SYSTM Half Monty | Progressive ramp followed by a 20-minute heart-rate-constrained effort. One rider observed a start near 50% of MAP and increments near 6% of MAP. Wahoo does not publish a fixed watt schedule. | Stop pedalling at failure. The second effort helps distinguish riders with different aerobic and anaerobic profiles. [Wahoo](https://support.wahoofitness.com/hc/en-us/articles/4404067414418-The-Half-Monty-fitness-assessment-Everything-you-need-to-know) · [Rider observation](https://wahoox.forum.wahoofitness.com/t/first-ever-fitness-test-today/18676) |
| Garmin | Device-specific guided test with power and heart rate. Garmin directs riders to their device manual for targets. | Garmin documents a 20-minute power criterion for updating FTP. Its support page gives no fixed one-minute staircase or 75% rule. [Garmin](https://support.garmin.com/en-IE/?faq=i96M1HykRy4LgvA6bORZC9) |

**Spinbert protocol.** Warm up for 5 minutes at 100 W. Start the scored ramp at 100 W and add 20 W every minute. Stay seated and follow the displayed watts. Guidance mode requires the rider to change gears or resistance and a power source to score the test. ERG mode requests each target from the trainer. End the effort manually at exhaustion. Finishing the last available stage also starts the 5-minute cool-down at 80 W. The ceiling is the highest complete stage the trainer permits, up to 2,000 W. A rider who reaches it may have more capacity. A pause allows recovery and reduces comparability with an uninterrupted maximal test.

**Automatic stop.** During the scored steps, 10 continuous seconds below 60 rpm or below 80% of target ends the effort. Missing data supplies no evidence of failure. A pause or break in sensor coverage resets the countdown. A sustained cadence collapse can justify unloading an ERG trainer even while it still reports target power. The power rule covers trainers without cadence and guidance rides. A laboratory study used inability to maintain 60 ± 2 rpm for 10 seconds. Spinbert's power threshold and its application to self-selected cadence are engineering choices. Neither threshold has been validated for this app. [Ramp termination in a laboratory protocol](https://pmc.ncbi.nlm.nih.gov/articles/PMC7337348/)

**Score.** Multiply the highest continuous 60-second average of recorded ramp power by 0.75, then round once to whole watts. A partial final stage counts. Warm-up, cool-down, pauses and sensor gaps cannot complete a scoring minute. A recorded sample spanning an effort boundary is excluded because its mean can include power from outside the effort. Richard Stern reported that most riders in his coaching data sustained 72–77% of ramp peak minute power for an hour. For a 400 W minute this gives 288–308 W around the 300 W estimate. That range describes his observations, not an individual prediction interval. Ramp slope affects peak power, and anaerobic capacity affects individual results. Wahoo reports a mismatch in 17% of its riders without publishing an individual watt-error bound. Confirm a surprising result against sustained efforts before changing FTP. [Stern's original account](https://www.cyclecoach.com/blog/2025/1/29/how-the-ramp-test-ftp-estimation-was-created) · [Ramp slope experiment](https://doi.org/10.1152/japplphysiol.00090.2023) · [Wahoo](https://support.wahoofitness.com/hc/en-us/articles/4404067414418-The-Half-Monty-fitness-assessment-Everything-you-need-to-know)

## 20-minute test

The optional 65-minute test uses self-paced guidance. Warm up easily for 14 minutes, then ride three one-minute builds, each followed by one minute easy. Ride all out for five minutes, recover easily for ten, then hold the highest power you can sustain evenly for twenty minutes. Cool down for ten minutes. Use gears, resistance or simulated grade to set the effort. Only the second maximal effort counts toward the estimate.

Spinbert multiplies the recorded block average by 0.95 and rounds once to whole watts. The calculation weights each power sample by its duration. Samples that cross a block boundary establish sensor coverage but are excluded from the average because they also contain power from outside the block. A pause, early finish or gap in power coverage during the block prevents a suggestion. The rider can accept a valid suggestion in History.

The 95% conversion is a coaching convention. In a study comparing 20-minute estimates with 60-minute time trials, the group averages were close but individual riders showed wide differences. Treat the suggestion as a starting point and compare it with sustained training efforts. [TrainingPeaks guidance](https://help.trainingpeaks.com/hc/en-us/articles/204071934-How-to-Calculate-Threshold-Values-for-Power-Heart-Rate-or-Pace) · [Borszcz et al., 2018](https://pubmed.ncbi.nlm.nih.gov/29801189/)
