"""TempleRust promotion-policy/v1 and adversarial-policy/v2 (host side): decision logic only."""

REQUIRED_RUNS = 11
PROMOTION_THRESHOLD = 0.05


def median(samples: list) -> float:
    s = sorted(samples)
    n = len(s)
    if n == 0:
        return 0.0
    if n % 2 == 1:
        return float(s[n // 2])
    return (float(s[n // 2 - 1]) + float(s[n // 2])) / 2.0


def decide(baseline_cycles: list, candidate_cycles: list, framebuffer_match: bool,
           failures: int, runs_requested: int, runs_completed: int,
           same_boot: bool = True, same_source: bool = True) -> dict:
    """Return decision dict for one single-input experiment (v1 compatibility)."""
    inc = runs_completed >= REQUIRED_RUNS and runs_completed == runs_requested
    zero_fail = failures == 0
    ok_boot = same_boot
    ok_src = same_source
    cand_med = median(candidate_cycles) if candidate_cycles else 0.0
    base_med = median(baseline_cycles) if baseline_cycles else 0.0
    improvement = (base_med - cand_med) / base_med if base_med > 0 else 0.0
    accept = bool(
        inc and zero_fail and ok_boot and ok_src and framebuffer_match and
        improvement >= PROMOTION_THRESHOLD
    )
    return {
        "policy_version": "promotion-policy/v1",
        "result": "accept" if accept else "inconclusive",
        "reasons": [],
        "authorized": False,
        "improvement_fraction": improvement if base_med > 0 else 0.0,
        "baseline_median": base_med,
        "candidate_median": cand_med,
        "framebuffer_match": framebuffer_match,
        "failures": failures,
        "runs_completed": runs_completed,
        "required_runs": REQUIRED_RUNS,
        "promotion_threshold": PROMOTION_THRESHOLD,
    }


def decide_multi_input(per_input: list, required_runs: int = REQUIRED_RUNS,
                       threshold: float = PROMOTION_THRESHOLD,
                       same_boot: bool = True, same_source: bool = True) -> dict:
    """Milestone 2 adversarial policy:
    Accept = Performance_Improvement AND Functional_Equivalence(pixels + ret, all inputs)
             AND Repeat_Consistency(all runs) AND State_Integrity(before == after, eq init).
    """
    reasons = []
    if not per_input:
        return {
            "policy_version": "adversarial-policy/v2",
            "result": "reject",
            "reasons": ["insufficient_runs"],
            "authorized": False,
            "improvement_fraction": 0.0,
            "per_input_improvements": [],
            "baseline_median": 0.0,
            "candidate_median": 0.0,
            "threshold": threshold,
            "required_runs": required_runs,
            "runs_completed": 0,
        }

    init_eq = all(
        e["baseline"]["initial_state_crc"] == e["candidate"]["initial_state_crc"]
        and e["baseline"]["state_before"] == e["baseline"]["initial_state_crc"]
        and e["candidate"]["state_before"] == e["candidate"]["initial_state_crc"]
        for e in per_input
    )
    if not init_eq:
        reasons.append("initial_state_mismatch")

    pixel_match = all(
        e["baseline"]["framebuffer_crc"] == e["candidate"]["framebuffer_crc"]
        for e in per_input
    )
    if not pixel_match:
        reasons.append("functional_equivalence_failed")

    ret_match = all(
        e["baseline"]["ret"] == e["candidate"]["ret"]
        for e in per_input
    )
    if not ret_match:
        reasons.append("return_value_mismatch")

    repeat_ok = all(
        e["baseline"]["crc_mismatches"] == 0
        and e["baseline"]["ret_mismatches"] == 0
        and e["candidate"]["crc_mismatches"] == 0
        and e["candidate"]["ret_mismatches"] == 0
        for e in per_input
    )
    if not repeat_ok:
        reasons.append("repeat_inconsistency")

    state_ok = all(
        e["baseline"]["state_ok"]
        and e["baseline"]["state_before"] == e["baseline"]["state_after"]
        and e["candidate"]["state_ok"]
        and e["candidate"]["state_before"] == e["candidate"]["state_after"]
        for e in per_input
    )
    if not state_ok:
        reasons.append("state_integrity_failed")

    improvements = []
    base_medians = []
    cand_medians = []
    min_runs_completed = min(
        min(e["baseline"]["runs_completed"], e["candidate"]["runs_completed"])
        for e in per_input
    )
    runs_ok = all(
        e["baseline"]["runs_completed"] >= required_runs
        and e["baseline"]["runs_completed"] == e["runs_requested"]
        and e["candidate"]["runs_completed"] >= required_runs
        and e["candidate"]["runs_completed"] == e["runs_requested"]
        for e in per_input
    )
    failures_total = sum(
        e["baseline"]["failures"] + e["candidate"]["failures"]
        for e in per_input
    )

    for e in per_input:
        bm = median(e["baseline"]["cycles"])
        cm = median(e["candidate"]["cycles"])
        base_medians.append(bm)
        cand_medians.append(cm)
        imp = (bm - cm) / bm if bm > 0 else 0.0
        improvements.append(imp)

    min_improvement = min(improvements) if improvements else 0.0
    if min_improvement < threshold:
        reasons.append("insufficient_improvement")
    if not runs_ok:
        reasons.append("insufficient_runs")
    if failures_total > 0:
        reasons.append("failed_runs")
    if not same_boot:
        reasons.append("boot_id_mismatch")
    if not same_source:
        reasons.append("source_hash_mismatch")

    result = "accept" if not reasons else "reject"
    if result == "accept":
        reasons = ["all_policy_checks_passed"]

    return {
        "policy_version": "adversarial-policy/v2",
        "result": result,
        "reasons": reasons,
        "authorized": False,
        "improvement_fraction": min_improvement,
        "per_input_improvements": improvements,
        "baseline_median": median(base_medians),
        "candidate_median": median(cand_medians),
        "threshold": threshold,
        "required_runs": required_runs,
        "runs_completed": min_runs_completed,
    }
