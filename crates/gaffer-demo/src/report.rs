//! Human-readable rendering of season and career reports.

use std::fmt::Write;

use crate::model::{
    BoardUpdate, CareerReport, ClubFinance, ContractEvent, CupTieReport, DevelopmentEvent,
    SeasonReport, TableLine, TransferRecord, YouthSigning,
};

/// Renders a single season as a standalone report.
pub fn render(report: &SeasonReport) -> String {
    let mut out = String::new();

    let _ = writeln!(out, "OpenGaffer — Season Demo");
    let _ = writeln!(
        out,
        "seed: {} · clubs: {} · digest: {}",
        report.seed, report.clubs, report.digest
    );
    let _ = writeln!(out);

    render_body(&mut out, report);
    out
}

/// Renders a full career: every season followed by a career summary.
pub fn render_career(career: &CareerReport) -> String {
    let mut out = String::new();

    let _ = writeln!(out, "OpenGaffer — Career Demo");
    let _ = writeln!(
        out,
        "seed: {} · clubs: {} · seasons: {} · matches: {} · digest: {}",
        career.seed,
        career.clubs,
        career.seasons.len(),
        career.total_matches,
        career.digest
    );

    for season in &career.seasons {
        let _ = writeln!(out);
        let _ = writeln!(out, "=== Season {} ===", season.season);
        let _ = writeln!(out, "season_digest: {}", season.digest);
        render_body(&mut out, season);
    }

    render_career_summary(&mut out, career);
    out
}

fn render_body(out: &mut String, report: &SeasonReport) {
    render_transfers(out, &report.transfers);
    render_table(out, &report.table);
    render_scorers(out, report);
    render_cup(out, report);
    render_finances(out, &report.finances);
    render_board(out, &report.board);
    render_youth(out, &report.youth);
    render_contracts(out, &report.contracts);
    render_development(out, &report.development);
    render_summary(out, report);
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

fn render_finances(out: &mut String, finances: &[ClubFinance]) {
    let _ = writeln!(out, "Finances");
    let _ = writeln!(out, "========");
    let _ = writeln!(
        out,
        "{:<28} {:>3} {:>8} {:>8} {:>8} {:>8} {:>8} {:>8} {:>8}",
        "Club", "Pos", "Matchday", "Prize", "Sponsor", "Wages", "Spend", "Net", "Budget"
    );
    for finance in finances {
        let _ = writeln!(
            out,
            "{:<28} {:>3} {:>8} {:>8} {:>8} {:>8} {:>8} {:>8} {:>8}",
            finance.club,
            finance.position,
            format_amount(finance.matchday),
            format_amount(finance.prize),
            format_amount(finance.sponsorship),
            format_amount(finance.wages),
            format_amount(finance.transfers),
            format_amount(finance.net),
            format_amount(finance.budget)
        );
    }
    let _ = writeln!(out);
}

fn render_board(out: &mut String, board: &[BoardUpdate]) {
    let _ = writeln!(out, "Board Confidence");
    let _ = writeln!(out, "================");
    let _ = writeln!(
        out,
        "{:<28} {:>6} {:>3} {:>5} {:>10}",
        "Club", "Target", "Pos", "Delta", "Confidence"
    );
    for update in board {
        let _ = writeln!(
            out,
            "{:<28} {:>6} {:>3} {:>+5} {:>10}",
            update.club, update.target, update.position, update.delta, update.confidence
        );
    }
    let _ = writeln!(out);
}

fn render_youth(out: &mut String, youth: &[YouthSigning]) {
    let _ = writeln!(out, "Youth Intake");
    let _ = writeln!(out, "============");

    let mut current = "";
    let mut first = true;
    for signing in youth {
        if signing.club != current {
            if !first {
                let _ = writeln!(out);
            }
            let _ = write!(out, "{:<28}", signing.club);
            current = &signing.club;
            first = false;
        }
        let _ = write!(
            out,
            " {} ({}, {}→{})",
            signing.player, signing.age, signing.ability, signing.potential
        );
    }
    if !first {
        let _ = writeln!(out);
    }
    let _ = writeln!(out, "{} academy players promoted", youth.len());
    let _ = writeln!(out);
}

fn render_contracts(out: &mut String, contracts: &[ContractEvent]) {
    let _ = writeln!(out, "Contracts");
    let _ = writeln!(out, "=========");

    let renewed = contracts
        .iter()
        .filter(|event| event.kind == crate::model::ContractKind::Renewed)
        .count();
    let released = contracts
        .iter()
        .filter(|event| event.kind == crate::model::ContractKind::Released)
        .count();
    let signed = contracts
        .iter()
        .filter(|event| event.kind == crate::model::ContractKind::Signed)
        .count();
    let _ = writeln!(
        out,
        "{renewed} renewed · {released} released · {signed} signed"
    );

    for event in contracts.iter().take(12) {
        let _ = writeln!(
            out,
            "  {:<8} {:<28} {}",
            event.kind.label(),
            event.player,
            event.club
        );
    }
    if contracts.len() > 12 {
        let _ = writeln!(out, "  … and {} more", contracts.len() - 12);
    }
    let _ = writeln!(out);
}

fn render_development(out: &mut String, development: &[DevelopmentEvent]) {
    let _ = writeln!(out, "Development");
    let _ = writeln!(out, "===========");

    let mut changes: Vec<&DevelopmentEvent> = development.iter().collect();
    changes.sort_by_key(|change| std::cmp::Reverse(i16::from(change.to) - i16::from(change.from)));

    for change in changes.iter().take(12) {
        let delta = i16::from(change.to) - i16::from(change.from);
        let _ = writeln!(
            out,
            "  {:<28} {:<24} age {:>2}  {}→{} ({:+})",
            change.player, change.club, change.age, change.from, change.to, delta
        );
    }
    if changes.len() > 12 {
        let _ = writeln!(out, "  … and {} more", changes.len() - 12);
    }
    let _ = writeln!(out);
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

fn render_career_summary(out: &mut String, career: &CareerReport) {
    let _ = writeln!(out);
    let _ = writeln!(out, "Career Summary");
    let _ = writeln!(out, "==============");
    let _ = writeln!(
        out,
        "Seasons: {} · matches: {} · total spend: {}",
        career.seasons.len(),
        career.total_matches,
        format_amount(career.total_spend)
    );

    if career.titles.is_empty() {
        let _ = writeln!(out, "Titles: none");
    } else {
        let titles: Vec<String> = career
            .titles
            .iter()
            .map(|title| format!("{} ({})", title.club, title.titles))
            .collect();
        let _ = writeln!(out, "Titles: {}", titles.join(", "));
    }

    if let Some(signing) = &career.best_signing {
        let _ = writeln!(
            out,
            "Best signing: {} ({} → {}, season {}, {}, {} goals)",
            signing.player,
            signing.from,
            signing.to,
            signing.season,
            format_fee(signing.fee),
            signing.goals
        );
    } else {
        let _ = writeln!(out, "Best signing: none");
    }

    for season in &career.seasons {
        let champion = season.champion.as_deref().unwrap_or("none");
        let top_three: Vec<String> = season
            .table
            .iter()
            .take(3)
            .map(|row| format!("{}. {}", row.position, row.club))
            .collect();
        let _ = writeln!(
            out,
            "  Season {}: champion {} · top 3 [{}] · {} transfers · {} youth",
            season.season,
            champion,
            top_three.join(", "),
            season.transfers.len(),
            season.youth.len()
        );
    }
    let _ = writeln!(out, "career_digest: {}", career.digest);
}

fn format_fee(fee: i64) -> String {
    if fee == 0 {
        "free".to_owned()
    } else {
        format_amount(fee)
    }
}

fn format_amount(value: i64) -> String {
    let sign = if value < 0 { "-" } else { "" };
    let magnitude = value.abs();
    if magnitude >= 1_000 {
        format!("{sign}{:.1}M", magnitude as f64 / 1_000.0)
    } else {
        format!("{sign}{magnitude}k")
    }
}
