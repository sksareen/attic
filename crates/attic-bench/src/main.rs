use std::process::ExitCode;

use anyhow::{bail, Result};
use attic_bench::eval::{run, DEFAULT_SEED, FULL_CONVERSATIONS, QUICK_CONVERSATIONS};
use attic_bench::{bench_dir, gate, read_json, write_json, Metrics};

const USAGE: &str = "usage: attic-bench <quick|full|gate|baseline> [--conversations N] [--seed S]

  quick     ~5,000 conversations, prints one eval line
  full      100,000 conversations
  gate      run quick and compare with bench/baseline.json (exit 1 on regression)
  baseline  run quick and write bench/baseline.json";

fn parse_opts(args: &[String]) -> Result<(Option<usize>, u64)> {
    let (mut n, mut seed) = (None, DEFAULT_SEED);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--conversations" | "-n" => {
                n = Some(
                    it.next()
                        .ok_or_else(|| anyhow::anyhow!("missing value"))?
                        .parse()?,
                )
            }
            "--seed" => {
                seed = it
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("missing value"))?
                    .parse()?
            }
            other => bail!("unknown argument {other}\n{USAGE}"),
        }
    }
    Ok((n, seed))
}

fn measure(mode: &str, default_n: usize, args: &[String]) -> Result<Metrics> {
    let (n, seed) = parse_opts(args)?;
    let m = run(mode, n.unwrap_or(default_n), seed)?;
    println!("{}", m.line());
    write_json(&bench_dir().join("results/latest.json"), &m)?;
    Ok(m)
}

fn real_main() -> Result<ExitCode> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = args.first() else {
        println!("{USAGE}");
        return Ok(ExitCode::from(2));
    };
    let rest = &args[1..];
    match cmd.as_str() {
        "quick" => {
            measure("quick", QUICK_CONVERSATIONS, rest)?;
        }
        "full" => {
            measure("full", FULL_CONVERSATIONS, rest)?;
        }
        "baseline" => {
            let m = measure("quick", QUICK_CONVERSATIONS, rest)?;
            let p = bench_dir().join("baseline.json");
            write_json(&p, &m)?;
            println!("wrote {}", p.display());
        }
        "gate" => {
            let base = read_json(&bench_dir().join("baseline.json"))?;
            let cur = measure("quick", QUICK_CONVERSATIONS, rest)?;
            if (base.conversations, base.seed) != (cur.conversations, cur.seed) {
                bail!(
                    "baseline was recorded for {} conversations / seed {}, this run used {} / {}; re-run `attic-bench baseline`",
                    base.conversations, base.seed, cur.conversations, cur.seed
                );
            }
            let failures = gate::compare(&base, &cur);
            if failures.is_empty() {
                println!("gate PASS (vs bench/baseline.json)");
            } else {
                for f in &failures {
                    println!("{f}");
                }
                println!("gate FAIL: {} metric(s) regressed", failures.len());
                return Ok(ExitCode::from(1));
            }
        }
        "-h" | "--help" | "help" => println!("{USAGE}"),
        other => bail!("unknown command {other}\n{USAGE}"),
    }
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    match real_main() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::from(2)
        }
    }
}
