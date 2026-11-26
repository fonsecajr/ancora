//! Auto-start elevado sem prompt de UAC: tarefa agendada no logon (RunLevel Highest).

pub const TASK_NAME: &str = "Ancora";

fn exe_path() -> String {
    crate::win::self_exe_path().replace('\'', "''")
}

pub fn install() -> bool {
    let cmd = format!(
        "Register-ScheduledTask -TaskName '{TASK_NAME}' \
         -Action (New-ScheduledTaskAction -Execute '{}' -Argument 'service') \
         -Trigger (New-ScheduledTaskTrigger -AtLogOn) \
         -Settings (New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero)) \
         -RunLevel Highest -Force",
        exe_path()
    );
    let cmdline = format!("powershell.exe -NoProfile -Command \"{cmd}\"");
    let r = crate::launch::run_wait(&cmdline, 60000);
    let ok = matches!(r, Ok(0));
    if !ok {
        crate::log(&format!("install-task falhou: {r:?} via {cmdline}"));
    }
    ok
}

pub fn uninstall() -> bool {
    let cmdline = format!(
        "powershell.exe -NoProfile -Command \"Unregister-ScheduledTask -TaskName '{TASK_NAME}' -Confirm:$false\""
    );
    matches!(crate::launch::run_wait(&cmdline, 60000), Ok(0))
}

/// A tarefa existe na pasta de tarefas do Agendador? Tarefas na raiz ficam como
/// um arquivo com o nome da tarefa.
pub fn task_exists_in(tasks_dir: &std::path::Path) -> bool {
    tasks_dir.join(TASK_NAME).is_file()
}

/// Auto-start ligado? Consulta o disco, sem lançar processo: isto roda a cada
/// abertura do menu da bandeja, e um PowerShell ali piscava uma janela, roubava
/// o foco e deixava o menu sem resposta.
pub fn enabled() -> bool {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    task_exists_in(&std::path::Path::new(&root).join("System32").join("Tasks"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_start_ligado_quando_o_arquivo_da_tarefa_existe() {
        let dir = std::env::temp_dir().join(format!("ancora-teste-tarefas-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!task_exists_in(&dir));
        std::fs::write(dir.join(TASK_NAME), b"<Task/>").unwrap();
        assert!(task_exists_in(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
