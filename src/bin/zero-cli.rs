fn main() -> std::process::ExitCode {
    if let Err(error) = zero_model::cli() {
        eprintln!("{error}");
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}
