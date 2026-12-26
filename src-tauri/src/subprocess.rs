/// Prevent a console-subsystem child from opening a visible console window on Windows.
///
/// `CREATE_NO_WINDOW` is required because redirecting or nulling stdio does not stop Windows from
/// allocating a console for a console-subsystem executable. Other platforms need no equivalent.
pub(crate) fn no_console_window(command: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;

        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }

    #[cfg(not(windows))]
    let _ = command;
}
