//! Human-readable rendering of a [`SeasonReport`].

use std::fmt::Write;

use crate::model::{CupTieReport, SeasonReport, TableLine, TransferRecord};

/// Renders the full demo report as a single string.
pub fn render(report: &SeasonReport) -> String {
    let mut out = String::new();

    let _ = writeln!(out, "OpenGaffer — Season Demo");
    let _ = writeln!(
        out,
        "seed: {} · clubs: {} · digest: {}",
        report.seed, report.clubs, report.digest
    );
    let _ = writeln!(out);

    render_transfers(&mut out, &report.transfers);
    render_table(&mut out, &report.table);
    render_scorers(&mut out, report);
    render_cup(&mut out, report);
    render_summary(&mut out, report);

    out
}

fn render_transfers(out: &mut String, transfers: &[TransferRecord]) {
    let _ = writeln!(out, "Transfers");
    let _ = writeln!(out, "=========");
    let _ = writeln!(
        out,
        "{:<28} {:<26} {:<26} {:>8}",
        "Player", "From", "To", "Fee"
    );

    let mut spent = 0i64;
    for transfer in transfers {
        spent += transfer.fee;
        let _ = writeln!(
            out,
            "{:<28} {:<26} {:<26} {:>8}",
            transfer.player,
            transfer.from,
            transfer.to,
            format_fee(transfer.fee)
        );
    }

    let _ = writeln!(
        out,
        "{} transfers · {} spent",
        transfers.len(),
        format_fee(spent)
    );
    let _ = writeln!(out);
}

fn render_table(out: &mut String, table: &[TableLine]) {
    let _ = writeln!(out, "Final Table");
    let _ = writeln!(out, "===========");
    let _ = writeln!(
        out,
        "{:<3} {:<28} {:>3} {:>3} {:>3} {:>3} {:>4} {:>4} {:>4} {:>4}",
        "Pos", "Club", "P", "W", "D", "L", "GF", "GA", "GD", "Pts"
    );
    for row in table {
        let _ = writeln!(
            out,
            "{:<3} {:<28} {:>3} {:>3} {:>3} {:>3} {:>4} {:>4} {:>4} {:>4}",
            format!("{}.", row.position),
            row.club,
            row.played,
            row.won,
            row.drawn,
            row.lost,
            row.goals_for,
            row.goals_against,
            row.goal_difference,
            row.points
        );
    }
    let _ = writeln!(out);
}

fn render_scorers(out: &mut String, report: &SeasonReport) {
    let _ = writeln!(out, "Top Scorers");
    let _ = writeln!(out, "===========");
    for (index, scorer) in report.top_scorers.iter().enumerate() {
        let _ = writeln!(
            out,
            "{:>2}. {:<28} {:<24} {:>3}",
            index + 1,
            scorer.player,
            scorer.club,
            scorer.goals
        );
    }
    let _ = writeln!(out);
}

fn render_cup(out: &mut String, report: &SeasonReport) {
    let _ = writeln!(out, "Liguilla");
    let _ = writeln!(out, "========");

    let mut current_round = "";
    for tie in &report.cup.ties {
        if tie.round != current_round {
            let _ = writeln!(out, "{}", tie.round);
            current_round = &tie.round;
        }
        render_tie(out, tie);
    }

    let champion = report.champion.as_deref().unwrap_or("none");
    let _ = writeln!(out, "Champion: {champion}");
    let _ = writeln!(out);
}

fn render_tie(out: &mut String, tie: &CupTieReport) {
    let _ = writeln!(out, "  {} vs {}", tie.home, tie.away);
    let mut details = String::new();
    for (index, leg) in tie.legs.iter().enumerate() {
        if index > 0 {
            details.push_str(" | ");
        }
        let _ = write!(details, "Leg {} {}-{}", index + 1, leg.0, leg.1);
    }
    let _ = write!(details, " | Agg {}-{}", tie.aggregate.0, tie.aggregate.1);
    if let Some((host, visitor)) = tie.penalties {
        let _ = write!(details, " | Pens {host}-{visitor}");
    }
    let _ = writeln!(out, "    {details} → {} ({})", tie.winner, tie.decided_by);
}

fn render_summary(out: &mut String, report: &SeasonReport) {
    let _ = writeln!(out, "Season Summary");
    let _ = writeln!(out, "==============");
    let _ = writeln!(
        out,
        "League: {} matches · {} goals · {} yellow · {} red · {} injuries",
        report.league_matches, report.goals, report.yellow_cards, report.red_cards, report.injuries
    );

    let minimums_ok = report
        .club_summaries
        .iter()
        .all(|club| club.players >= 16 && club.goalkeepers >= 2);
    let _ = writeln!(
        out,
        "Squads: {} clubs, {} players; minimums 16 players / 2 goalkeepers: {}",
        report.club_summaries.len(),
        report
            .club_summaries
            .iter()
            .map(|club| club.players)
            .sum::<usize>(),
        if minimums_ok { "met" } else { "VIOLATED" }
    );
    let _ = writeln!(
        out,
        "Matches: {} league + {} Liguilla = {}",
        report.league_matches,
        report.cup_matches,
        report.league_matches + report.cup_matches
    );
    let _ = writeln!(out, "season_digest: {}", report.digest);
}

fn format_fee(fee: i64) -> String {
    if fee == 0 {
        "free".to_owned()
    } else if fee >= 1_000 {
        format!("{:.1}M", fee as f64 / 1_000.0)
    } else {
        format!("{fee}k")
    }
}
