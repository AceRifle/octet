//! `octet skills`, `octet remember` and `octet memory`.

use std::path::Path;

use anyhow::{anyhow, bail, Result};
use clap::Subcommand;
use octet_core::model::SkillInfo;
use octet_core::paths::Paths;
use octet_engine::Client;

#[derive(Subcommand)]
pub enum SkillsCommand {
    /// Show the skills the AI can use here, or switch one on or off:
    /// `octet skills ship off`.
    Skills {
        /// The skill to switch (leave out to see them all).
        name: Option<String>,
        /// on or off.
        value: Option<String>,
    },
    /// Remember something about this project for every later conversation.
    Remember {
        /// What to remember, e.g. "we use pnpm, not npm".
        #[arg(required = true)]
        text: Vec<String>,
    },
    /// Show what Octet remembers about this project.
    Memory,
}

pub async fn run(paths: &Paths, project_dir: &Path, command: SkillsCommand) -> Result<()> {
    let (client, _) = crate::reach::connect(paths).await?;
    match command {
        SkillsCommand::Skills { name: None, .. } => {
            for skill in client.skills(Some(project_dir)).await? {
                println!(
                    "{:<16} {:<4} {:<9} {}",
                    skill.name,
                    if skill.enabled { "on" } else { "off" },
                    skill.source,
                    skill.description
                );
            }
            println!("\nThe AI loads a skill when it does that kind of work. Use one yourself by starting a");
            println!("message with its name, e.g. /debug the login is broken");
            println!("Switch one off with: octet skills <name> off");
        }
        SkillsCommand::Skills { name: Some(name), value } => {
            let skills = client.skills(Some(project_dir)).await?;
            let Some(value) = value else {
                let skill = find(&skills, &name)?;
                println!("{}", if skill.enabled { "on" } else { "off" });
                return Ok(());
            };
            let on = match value.trim().to_ascii_lowercase().as_str() {
                "on" | "yes" | "true" | "1" => true,
                "off" | "no" | "false" | "0" => false,
                other => bail!("`{other}` is neither on nor off."),
            };
            println!("{}", switch_skill(&client, &skills, &name, Some(on)).await?);
        }
        SkillsCommand::Remember { text } => {
            client.remember(project_dir, &text.join(" ")).await?;
            println!("Remembered for this project. See it all with: octet memory");
        }
        SkillsCommand::Memory => {
            let text = client.memory(project_dir).await?;
            if text.is_empty() {
                println!("Nothing is remembered for this project yet. Add something with:");
                println!("  octet remember \"we use pnpm, not npm\"");
            } else {
                println!("{text}");
            }
        }
    }
    Ok(())
}

fn find<'a>(skills: &'a [SkillInfo], name: &str) -> Result<&'a SkillInfo> {
    let wanted = name.trim();
    skills.iter().find(|skill| skill.name.eq_ignore_ascii_case(wanted)).ok_or_else(|| {
        let names: Vec<&str> = skills.iter().map(|skill| skill.name.as_str()).collect();
        anyhow!("There is no skill called `{wanted}`. Available: {}", names.join(", "))
    })
}

/// Switch a skill on or off (`None`: the other way from now). Answers with
/// what to tell the user.
pub async fn switch_skill(
    client: &Client,
    skills: &[SkillInfo],
    name: &str,
    on: Option<bool>,
) -> Result<String> {
    let skill = find(skills, name)?;
    let on = on.unwrap_or(!skill.enabled);
    let mut settings = client.settings().await?;
    settings.disabled_skills.retain(|off| !off.eq_ignore_ascii_case(&skill.name));
    if !on {
        settings.disabled_skills.insert(skill.name.clone());
    }
    client.set_settings(settings).await?;
    Ok(if on {
        format!("The skill {} is on.", skill.name)
    } else {
        format!("The skill {} is off: the AI is no longer told about it.", skill.name)
    })
}
