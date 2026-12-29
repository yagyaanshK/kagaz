//! `kagaz`: the command-line face of Kagaz. Everything the desktop app can do,
//! scriptable and fast.

use anyhow::{Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use kagaz_core::drivers::{self, install};
use kagaz_core::ipp::status::PrinterStatus;
use kagaz_core::output::{human_size, parse_size, Format, OutputOptions};
use kagaz_core::print::{Event as PrintEvent, PrintRequest, Sides};
use kagaz_core::scan::{ColorMode, Event, Paper, ScanRequest, Source};
use kagaz_core::{
    discover, explain, open_ports, Device, DiscoverOptions, Host, Protocol, SelectError,
};
use std::path::PathBuf;
use std::time::Duration;

mod fans;
mod lights;
mod remote;
mod tv;

#[derive(Parser)]
#[command(
    name = "kagaz",
    version,
    about = "Printers and scanners that just work"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Find printers and scanners on the network and USB, and say what they can do
    Discover {
        /// Seconds to listen for answers
        #[arg(long, default_value_t = 3)]
        timeout: u64,
        /// Print machine-readable JSON instead of a table
        #[arg(long, alias = "report")]
        json: bool,
        /// Skip mDNS/DNS-SD (AirPrint, IPP Everywhere, eSCL announcements)
        #[arg(long)]
        no_mdns: bool,
        /// Skip WS-Discovery (the Windows "Web Services" protocol)
        #[arg(long)]
        no_wsd: bool,
        /// Skip the USB bus
        #[arg(long)]
        no_usb: bool,
        /// Skip SNMP (the broadcast question for printers that announce nothing)
        #[arg(long)]
        no_snmp: bool,
    },
    /// Say in plain words whether this computer can print to and scan from a device, and what would fix it
    Explain {
        /// Its number in `kagaz discover`, an IP address, hostname, USB vendor:product id, or part of its name
        device: String,
        /// Seconds to listen for answers while finding the device
        #[arg(long, default_value_t = 3)]
        timeout: u64,
        /// Print machine-readable JSON instead of prose
        #[arg(long)]
        json: bool,
    },
    /// Scan without a driver (WSD or eSCL) to a PDF, JPEG or PNG file
    Scan {
        /// Its number in `kagaz discover`, an IP address, hostname, or part of its name
        device: String,
        /// Where the paper is; auto = the feeder if it has paper, else the glass
        #[arg(long, value_enum, default_value_t = SourceArg::Auto)]
        source: SourceArg,
        /// Resolution in dots per inch
        #[arg(long, default_value_t = 300)]
        dpi: u32,
        /// Colour, grey or black-and-white (converted here if the scanner only does colour)
        #[arg(long, value_enum, default_value_t = ModeArg::Color)]
        mode: ModeArg,
        /// Output format; defaults to the extension of --output, else pdf
        #[arg(long, value_enum)]
        format: Option<FormatArg>,
        /// Paper size to scan
        #[arg(long, value_enum, default_value_t = PaperArg::A4)]
        paper: PaperArg,
        /// Who talks to the scanner: driverless (Kagaz over eSCL/WSD) or driver (the installed vendor driver via SANE)
        #[arg(long, value_enum, default_value_t = EngineArg::Driverless)]
        engine: EngineArg,
        /// JPEG quality 1-100 when pages are re-encoded (default 85; untouched pages keep the scanner's quality)
        #[arg(long)]
        quality: Option<u8>,
        /// Keep each output file at or under this size, e.g. 2M or 500K; pages are re-encoded and shrunk as needed
        #[arg(long)]
        max_size: Option<String>,
        /// Output file (default: scan-<date>-<time>.<ext> in the current directory)
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Seconds to listen for answers while finding the device
        #[arg(long, default_value_t = 3)]
        timeout: u64,
    },
    /// Ask a printer how it is doing over IPP: state, problems, toner, paper, queue
    Status {
        /// Its number in `kagaz discover`, an IP address, hostname, or part of its name
        device: String,
        /// Seconds to listen for answers while finding the device
        #[arg(long, default_value_t = 3)]
        timeout: u64,
        /// Print machine-readable JSON instead of a table
        #[arg(long)]
        json: bool,
    },
    /// Print a PDF, JPEG or PNG without a driver (IPP Everywhere)
    Print {
        /// Its number in `kagaz discover`, an IP address, hostname, or part of its name
        device: String,
        /// The file to print
        file: PathBuf,
        /// Number of copies
        #[arg(long, default_value_t = 1)]
        copies: u32,
        /// one, long (two-sided, flip on the long edge) or short
        #[arg(long, value_enum, default_value_t = SidesArg::One)]
        sides: SidesArg,
        /// Paper size; the printer's default when not given
        #[arg(long, value_enum)]
        paper: Option<PaperArg>,
        /// Print in black and white even on a colour printer
        #[arg(long)]
        gray: bool,
        /// Only these pages of a PDF, like "1-3,5"
        #[arg(long)]
        pages: Option<String>,
        /// Print through this system print queue (and so its installed driver); see `kagaz queues`
        #[arg(long, conflicts_with = "driver")]
        queue: Option<String>,
        /// Print through the system print queue that matches the device (its installed driver)
        #[arg(long)]
        driver: bool,
        /// Do everything except send the job: render, and ask the printer to validate it
        #[arg(long)]
        dry_run: bool,
        /// Seconds to listen for answers while finding the device
        #[arg(long, default_value_t = 3)]
        timeout: u64,
    },
    /// List this computer's print queues (the printers its installed drivers print to)
    Queues {
        /// Print machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Photocopy: scan the originals and print them, without saving a file
    Copy {
        /// The scanner: its number in `kagaz discover`, an IP address, hostname, or part of its name
        device: String,
        /// Print on this printer instead of the scanner's own (same kinds of selector)
        #[arg(long)]
        to: Option<String>,
        /// Where the originals are; auto = the feeder if it has paper, else the glass
        #[arg(long, value_enum, default_value_t = SourceArg::Auto)]
        source: SourceArg,
        /// Scan resolution in dots per inch (150 draft, 300 normal, 600 fine)
        #[arg(long, default_value_t = 300)]
        dpi: u32,
        /// Colour, grey or black-and-white
        #[arg(long, value_enum, default_value_t = ModeArg::Gray)]
        mode: ModeArg,
        /// Paper size, for the scan and the print
        #[arg(long, value_enum, default_value_t = PaperArg::A4)]
        paper: PaperArg,
        /// Keep the original's size (actual) or fill the paper (fill)
        #[arg(long, value_enum, default_value_t = FitArg::Actual)]
        fit: FitArg,
        /// Number of copies
        #[arg(long, default_value_t = 1)]
        copies: u32,
        /// one, long (two-sided, flip on the long edge) or short
        #[arg(long, value_enum, default_value_t = SidesArg::One)]
        sides: SidesArg,
        /// Print through this system print queue (its installed driver)
        #[arg(long, conflicts_with = "driver")]
        queue: Option<String>,
        /// Print through the system print queue that matches the printer
        #[arg(long)]
        driver: bool,
        /// Scan, then only ask the printer whether it takes the job
        #[arg(long)]
        dry_run: bool,
        /// Seconds to listen for answers while finding the devices
        #[arg(long, default_value_t = 3)]
        timeout: u64,
    },
    /// Find, download and install the vendor's official driver for a device, after showing exactly what it will do
    Driver {
        /// Its number in `kagaz discover`, an IP address, hostname, or part of its name
        device: String,
        /// Only show the plan, change nothing
        #[arg(long)]
        plan: bool,
        /// Go ahead without the "yes" question (you have read the plan)
        #[arg(long)]
        yes: bool,
        /// Undo a previous install instead
        #[arg(long)]
        remove: bool,
        /// Where downloaded packages are kept (default: the cache folder, or KAGAZ_DOWNLOAD_DIR)
        #[arg(long)]
        download_dir: Option<PathBuf>,
        /// Where scans started from the device's own button are saved (default: ~/Scans)
        #[arg(long)]
        scans_dir: Option<PathBuf>,
        /// Seconds to listen for answers while finding the device
        #[arg(long, default_value_t = 3)]
        timeout: u64,
    },
    /// Handler for a scanner's own Scan button: pull the pages with the vendor's tool and save them
    ScanButton {
        /// The SANE device name the vendor's listener passes, e.g. brother4:net1;dev0
        #[arg(trailing_var_arg = true)]
        device: Vec<String>,
        /// Which button action this is: file, image or ocr (picks Brother's settings file and the output format)
        #[arg(long, default_value = "file")]
        action: String,
        /// Folder to save into (default: ~/Scans)
        #[arg(long)]
        dir: Option<PathBuf>,
        /// pdf, jpeg or png (default: jpeg for image, pdf otherwise)
        #[arg(long, value_enum)]
        format: Option<FormatArg>,
        /// color, gray or bw
        #[arg(long, value_enum, default_value_t = ModeArg::Color)]
        mode: ModeArg,
    },
    /// Show or change the settings behind a Brother's Scan button (per-user copies of Brother's own files)
    ButtonSettings {
        /// Change one action: `--set image resolution=300 size=A4 duplex=off` (actions: file, image, ocr, email)
        #[arg(long, num_args = 2.., value_name = "ACTION KEY=VALUE")]
        set: Vec<String>,
        /// Delete the per-user copy for an action (or `all`) so Brother's default applies again
        #[arg(long, value_name = "ACTION")]
        reset: Option<String>,
        /// Print machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Tapo cameras through your TP-Link account, the way the Tapo app reaches them
    #[command(subcommand)]
    Tapo(TapoCommand),
    /// Xiaomi (Mi Home) cameras through your Xiaomi account
    #[command(subcommand)]
    Xiaomi(XiaomiCommand),
    /// Cameras: serve every camera for viewing (Tapo through your account) and start the video engine
    Cameras {
        /// Port for the video engine's local API and player (127.0.0.1 only)
        #[arg(long, default_value_t = 1984)]
        port: u16,
    },
    /// Video doorbell (intercom): register to its SIP server and ring when someone presses the bell
    #[command(subcommand)]
    Intercom(IntercomCommand),
    /// Make a printer flash its display so you know which one it is
    Identify {
        /// Its number in `kagaz discover`, an IP address, hostname, or part of its name
        device: String,
        /// Seconds to listen for answers while finding the device
        #[arg(long, default_value_t = 3)]
        timeout: u64,
    },
    /// Ceiling fans (Atomberg): the fans you added, by room, how each is now, and the ones within reach
    Fans {
        /// Seconds to listen for fans over Bluetooth and on the Wi-Fi network
        #[arg(long, default_value_t = 6.0)]
        seconds: f32,
        /// List the remembered fans only, without looking for them
        #[arg(long)]
        no_scan: bool,
        /// Also connect to each added fan within Bluetooth reach to read how it
        /// is now (a fan takes only so many connections before it needs
        /// switching off at the wall, so a plain listing only listens)
        #[arg(long)]
        read: bool,
        /// Machine-readable output
        #[arg(long)]
        json: bool,
    },
    /// One fan: on, off, speed, light, sleep, timer; add, name, put in a room, forget
    Fan {
        /// The fan's name, its id, or the end of its id (`kagaz fans` lists them)
        fan: String,
        #[command(subcommand)]
        action: fans::FanAction,
    },
    /// Smart lights (Tuya: Wipro, Smart Life and others): the ones you added, and those on the network
    Lights {
        /// Seconds to listen for them
        #[arg(long, default_value_t = 7.0)]
        seconds: f32,
    },
    /// One light: how it is, or change it (on, off, 40%, warm, soft, cool, daylight, blue)
    Light {
        /// The light's name
        light: String,
        /// What to tell it, in this order
        to: Vec<String>,
        /// Reach it over Bluetooth instead of the network (a combo light off the Wi-Fi)
        #[arg(long, short)]
        bluetooth: bool,
    },
    /// Sign in to a Wipro / Smart Life account to add its lights and their keys
    LightLogin {
        /// The account's email address
        email: String,
        /// The dialing code of the account's country (India is 91)
        #[arg(long, default_value = "91")]
        country: String,
        /// A room to put the added lights in
        #[arg(long, default_value = "")]
        room: String,
    },
    /// The rooms the fans are in: list, add, rename, remove
    Rooms {
        #[command(subcommand)]
        action: Option<fans::RoomAction>,
    },
    /// Your computers and phones: every way to reach each, how it does now, and ssh over whichever answers
    Remote {
        #[command(subcommand)]
        action: Option<remote::RemoteAction>,
    },
    /// TVs & displays found nearby, and the ways each answers (Cast, AirPlay, screen mirroring, remote control)
    Tvs {
        #[command(subcommand)]
        action: Option<tv::TvsAction>,
        /// Seconds to listen on the network
        #[arg(long, default_value_t = 4.0)]
        seconds: f32,
        /// Also look over Wi-Fi Direct (20 seconds at least), which finds TVs
        /// on no network whose screen sharing is on (Linux)
        #[arg(long)]
        direct: bool,
        /// Machine-readable output
        #[arg(long)]
        json: bool,
    },
    /// One TV: show this computer's picture on it, set its volume, or be its remote control
    Tv {
        /// Part of the TV's name, or its address (`kagaz tvs` lists them)
        tv: String,
        #[command(subcommand)]
        action: tv::TvAction,
    },
}

#[derive(Subcommand)]
enum IntercomCommand {
    /// Save the SIP account (server details as flags; the secret from a file, never the command line)
    Setup {
        /// SIP server IP or name (from the device's Account -> Basic page)
        #[arg(long)]
        server: String,
        /// SIP server port
        #[arg(long, default_value_t = 5070)]
        port: u16,
        /// "tcp" or "udp"
        #[arg(long, default_value = "tcp")]
        transport: String,
        /// SIP user / register name (e.g. 20011001)
        #[arg(long)]
        user: String,
        /// Display name shown to the other side
        #[arg(long, default_value = "")]
        name: String,
        /// A file with `username=` and `password=` lines (the password stays out of shell history)
        #[arg(long)]
        from_file: std::path::PathBuf,
    },
    /// Register to the SIP server and report whether it accepted us
    Register {
        /// After registering, keep the connection open and print what the server sends (incoming calls)
        #[arg(long)]
        listen: bool,
    },
    /// Calls through the OneTouch cloud, on the account's own app line (sign in to OneTouch in the window first). Without options: sign in, report, sign out
    Cloud {
        /// Stay signed in and report rings until Ctrl+C
        #[arg(long)]
        listen: bool,
        /// With --listen: answer each ring and report the voice and video that arrive
        #[arg(long)]
        answer: bool,
        /// Call this device (its name, or part of it) and report what arrives
        #[arg(long)]
        call: Option<String>,
        /// Call this number instead; "self" calls the account's own line, which rings its other phones
        #[arg(long, conflicts_with = "call")]
        number: Option<String>,
        /// Seconds to stay in an answered call before hanging up
        #[arg(long, default_value_t = 15)]
        seconds: u64,
        /// Press this key once the call connects (# opens most doors)
        #[arg(long)]
        press: Option<char>,
        /// Watch this device's live video (its name, or part of it) for --seconds, by the window's own route (no helper), and report what arrives
        #[arg(long, conflicts_with_all = ["call", "number", "listen"])]
        watch: Option<String>,
        /// With --watch: ask for the door's sound too (the request the official app uses; nothing rings)
        #[arg(long, requires = "watch")]
        sound: bool,
        /// List the home's family members (their own logins) and stop
        #[arg(long, conflicts_with_all = ["call", "number", "listen", "watch"])]
        family: bool,
        /// Invite a family member with this first name (with --last, and --email and/or --mobile); OneTouch sends them their login
        #[arg(long, conflicts_with_all = ["call", "number", "listen", "watch"])]
        invite: Option<String>,
        /// With --invite: their last name
        #[arg(long, requires = "invite")]
        last: Option<String>,
        /// With --invite: the address the login is emailed to
        #[arg(long, requires = "invite")]
        email: Option<String>,
        /// With --invite: their mobile number (give --country-code too)
        #[arg(long, requires = "invite")]
        mobile: Option<String>,
        /// With --mobile: the country calling code, e.g. 91
        #[arg(long, requires = "mobile")]
        country_code: Option<String>,
        /// With --invite: a remark for the home's records
        #[arg(long, requires = "invite")]
        remark: Option<String>,
        /// Remove the family member with this id (see --family)
        #[arg(long, conflicts_with_all = ["call", "number", "listen", "watch", "invite"])]
        remove: Option<String>,
    },
    /// Wait for an incoming call (the doorbell) and report each ring; for Direct IP use port 5060
    Listen {
        /// UDP port to listen on
        #[arg(long, default_value_t = 5060)]
        port: u16,
    },
}

#[derive(Subcommand)]
enum XiaomiCommand {
    /// Sign in to your Xiaomi account. In a terminal it asks for each step; run by a script or an agent it stops at each step and prints the command that continues it
    Login {
        /// Email, phone number with its country code (+91...) or Xiaomi ID
        #[arg(long)]
        user: Option<String>,
        /// Read the password from standard input instead of asking for it
        #[arg(long)]
        password_stdin: bool,
        /// Sign in by scanning a QR code instead: no password, no codes
        #[arg(long, conflicts_with = "phone")]
        qr: bool,
        /// Sign in with your phone number and a code Xiaomi texts to it, no password (--user takes the number)
        #[arg(long)]
        phone: bool,
    },
    /// Continue a sign-in with the code Xiaomi sent by email or text message
    Code { code: String },
    /// Continue a sign-in with the characters in Xiaomi's captcha picture
    Captcha { text: String },
    /// Forget the saved sign-in
    Logout,
    /// List the account's cameras
    Cameras {
        #[arg(long)]
        json: bool,
    },
    /// Watch a camera's live view for a while, spoken by Kagaz itself, and say what came: to prove the path works
    Watch {
        /// Camera name, or part of it, or its device ID
        camera: String,
        #[arg(long, default_value_t = 10)]
        seconds: u64,
        /// auto, low or high
        #[arg(long, default_value = "high")]
        quality: String,
        /// Also save what comes to this file: an MP4 with sound when it ends in .mp4, else raw H.264 pictures
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Play the SD card from this unix time instead of the live view
        #[arg(long)]
        from: Option<i64>,
    },
    /// Which times the camera's SD card holds footage for, between two unix times
    Footage {
        camera: String,
        #[arg(long)]
        from: i64,
        #[arg(long)]
        to: i64,
        /// Ask every this many seconds
        #[arg(long, default_value_t = 600)]
        step: i64,
    },
}

#[derive(Subcommand)]
enum TapoCommand {
    /// Log in to your TP-Link account (asks for the email code if the account has one); the session is kept in a private file
    Login {
        /// Account email
        #[arg(long)]
        email: Option<String>,
        /// Do not keep the password for viewing cameras on the local network directly
        #[arg(long)]
        no_local: bool,
    },
    /// Forget the saved session
    Logout,
    /// List the account's cameras
    Cameras {
        #[arg(long)]
        json: bool,
    },
    /// Record a camera's live view through the relay to a file (MPEG-TS), to prove the path works
    Record {
        /// Camera name, or part of it, or its device id
        camera: String,
        /// How long to record
        #[arg(long, default_value_t = 10)]
        seconds: u64,
        /// Output file (default: tapo-<name>-<date>-<time>.ts)
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// HD or VGA
        #[arg(long, default_value = "HD")]
        resolution: String,
    },
    /// What is on a camera's SD card: the card, the days with footage, and one day's clips
    Recordings {
        /// Camera name, or part of it, or its device id
        camera: String,
        /// The day to list clips for, YYYY-MM-DD in the camera's own clock (default: today)
        #[arg(long)]
        date: Option<String>,
        /// How many days back to look for footage
        #[arg(long, default_value_t = 7)]
        days: u32,
        #[arg(long)]
        json: bool,
    },
    /// Copy cameras' recordings of one day into the local recordings folder (whole clips, as the camera sent them), skipping what is already there
    Fetch {
        /// Cameras (name, part of it, or device id); none means every camera on the account
        cameras: Vec<String>,
        /// Leave out these cameras
        #[arg(long)]
        except: Vec<String>,
        /// The day, YYYY-MM-DD on the cameras' own clock
        #[arg(long)]
        date: String,
        /// Only clips overlapping from this time of day (HH:MM)
        #[arg(long)]
        from: Option<String>,
        /// ... until this time of day (HH:MM)
        #[arg(long)]
        to: Option<String>,
    },
    /// Run as a recorder on an always-on computer: every day, in a download window,
    /// copy that day's footage from the cameras' SD cards into the recordings folder
    /// (carrying unfinished days over to the next night), and check the cameras'
    /// clocks regularly, correcting the times of a camera whose clock went wrong
    Nightly {
        /// Cameras (name, part of it, or device id); none means every camera on the account
        cameras: Vec<String>,
        /// Leave out these cameras
        #[arg(long)]
        except: Vec<String>,
        /// The footage to copy each day, HH:MM-HH:MM on the cameras' clocks
        #[arg(long, default_value = "10:00-18:00")]
        footage: String,
        /// When to download, HH:MM-HH:MM on this computer's clock; downloads stop at the end
        #[arg(long, default_value = "20:00-24:00")]
        window: String,
        /// Minutes between clock checks (0 turns the clock watcher off)
        #[arg(long, default_value_t = 15)]
        clock_minutes: u64,
        /// How many earlier days to finish when they were left incomplete
        #[arg(long, default_value_t = 7)]
        catch_up_days: u32,
    },
    /// Save recorded footage from a camera's SD card as an MP4 file (through the video engine)
    Download {
        /// Camera name, or part of it, or its device id
        camera: String,
        /// Start, "YYYY-MM-DD HH:MM[:SS]" in the camera's own clock
        #[arg(long)]
        from: String,
        /// End, "YYYY-MM-DD HH:MM[:SS]" or "+MM" minutes after the start
        #[arg(long)]
        to: String,
        /// Output file (default: <camera>-<from>.mp4 in the current folder)
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Save the camera's raw MPEG-TS instead, without the video engine
        #[arg(long)]
        ts: bool,
    },
}

#[derive(Clone, Copy, ValueEnum, PartialEq, Eq)]
enum EngineArg {
    Driverless,
    Driver,
}

#[derive(Clone, Copy, ValueEnum, PartialEq, Eq)]
enum SidesArg {
    One,
    Long,
    Short,
}

#[derive(Clone, Copy, ValueEnum, PartialEq, Eq)]
enum FitArg {
    Actual,
    Fill,
}

#[derive(Clone, Copy, ValueEnum, PartialEq, Eq)]
enum SourceArg {
    Auto,
    Glass,
    Feeder,
    Duplex,
}

#[derive(Clone, Copy, ValueEnum, PartialEq, Eq)]
enum ModeArg {
    Color,
    Gray,
    Bw,
}

#[derive(Clone, Copy, ValueEnum, PartialEq, Eq)]
enum FormatArg {
    Pdf,
    Jpeg,
    Png,
}

#[derive(Clone, Copy, ValueEnum, PartialEq, Eq)]
enum PaperArg {
    A4,
    Letter,
    Legal,
    Max,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::Discover {
            timeout,
            json,
            no_mdns,
            no_wsd,
            no_usb,
            no_snmp,
        } => {
            let opts = DiscoverOptions {
                timeout: Duration::from_secs(timeout),
                use_mdns: !no_mdns,
                use_wsd: !no_wsd,
                use_usb: !no_usb,
                use_snmp: !no_snmp,
            };
            let devices = discover(&opts)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&devices)?);
                return Ok(());
            }
            if devices.is_empty() {
                let network = opts.use_mdns || opts.use_wsd || opts.use_snmp;
                match (opts.use_usb, network) {
                    (true, true) => println!(
                        "No printers or scanners found on USB or within {timeout} s on the network."
                    ),
                    (true, false) => println!("No printers or scanners found on USB."),
                    _ => println!("No printers or scanners answered within {timeout} s."),
                }
                if network {
                    println!("Try a longer --timeout, and check that this computer and the device are on the same network.");
                }
                return Ok(());
            }
            for (i, d) in devices.iter().enumerate() {
                println!("{}. {}", i + 1, title(d));
                if let Some(m) = &d.model {
                    println!(
                        "  model      {}{}",
                        d.manufacturer
                            .as_deref()
                            .filter(|mf| !m.starts_with(mf))
                            .map(|mf| format!("{mf} "))
                            .unwrap_or_default(),
                        m
                    );
                }
                if !d.addresses.is_empty() {
                    let addrs: Vec<String> = d.addresses.iter().map(|a| a.to_string()).collect();
                    println!(
                        "  address    {}{}",
                        addrs.join(", "),
                        d.hostname
                            .as_deref()
                            .map(|h| format!("  ({h})"))
                            .unwrap_or_default()
                    );
                }
                if let Some(u) = &d.usb {
                    println!(
                        "  usb        bus {} device {}  ({:04x}:{:04x}){}",
                        u.bus,
                        u.address,
                        u.vendor_id,
                        u.product_id,
                        u.serial
                            .as_deref()
                            .map(|s| format!("  serial {s}"))
                            .unwrap_or_default()
                    );
                }
                if let Some(serial) = d.attribute("serial") {
                    println!("  serial     {serial}");
                }
                if let Some(pages) = d.attribute("pages_printed") {
                    println!("  pages      {pages} printed so far");
                }
                let protos: Vec<&str> = d.protocols().iter().map(|p| p.label()).collect();
                println!("  protocols  {}", protos.join(", "));
                let print_std = d.driverless_print_standards().join(", ");
                let scan_std = d.driverless_scan_standards().join(", ");
                if d.protocols() == [Protocol::Snmp] {
                    println!("  print      unknown: answers SNMP but advertises no print service");
                    println!("  scan       unknown: answers SNMP but advertises no scan service");
                    println!();
                    continue;
                }
                let driver_print = d.has_protocol(Protocol::PdlDataStream)
                    || d.has_protocol(Protocol::Lpd)
                    || d.has_protocol(Protocol::UsbPrinter);
                let driver_print_note = if d.has_protocol(Protocol::UsbPrinter) {
                    "needs the vendor's printer driver (classic USB printer port)"
                } else {
                    "needs a driver (raw/LPD only)"
                };
                println!(
                    "  print      {}",
                    verdict(
                        d.can_print_driverless(),
                        driver_print,
                        &format!("driverless ({print_std})"),
                        driver_print_note
                    )
                );
                let scan = if d.may_scan_over_ipp_usb() {
                    "likely, driverless over IPP-USB (eSCL); not checked over the cable yet"
                        .to_string()
                } else {
                    verdict(
                        d.can_scan_driverless(),
                        d.has_protocol(Protocol::SaneNet),
                        &format!("driverless ({scan_std})"),
                        "needs the vendor's scanner driver",
                    )
                };
                println!("  scan       {scan}");
                if let Some(note) = d.identity_note() {
                    println!("  note       {note}");
                }
                println!();
            }
            println!("Run `kagaz explain <number>` for what this computer can do with a device, or `kagaz scan <number>` to scan.");
            Ok(())
        }
        Command::Explain {
            device,
            timeout,
            json,
        } => {
            let devices = discover(&DiscoverOptions {
                timeout: Duration::from_secs(timeout),
                ..Default::default()
            })?;
            let d = select_device(&devices, &device)?;
            let host = Host::detect();
            let ports = d
                .addresses
                .iter()
                .find(|a| a.is_ipv4())
                .map(|ip| open_ports(*ip, Duration::from_millis(800)))
                .unwrap_or_default();
            let e = explain(d, &host, &ports);
            if json {
                println!("{}", serde_json::to_string_pretty(&e)?);
                return Ok(());
            }
            let place = if let Some(ip) = d.addresses.first() {
                format!("at {ip}")
            } else if let Some(u) = &d.usb {
                format!("on USB ({:04x}:{:04x})", u.vendor_id, u.product_id)
            } else {
                String::new()
            };
            println!(
                "{} {place}  (this computer runs {})",
                e.device,
                e.host.os.label()
            );
            println!();
            println!("Print: {}", e.print.summary);
            for line in &e.print.details {
                println!("  {line}");
            }
            println!();
            println!("Scan: {}", e.scan.summary);
            for line in &e.scan.details {
                println!("  {line}");
            }
            if !e.notes.is_empty() {
                println!();
                println!("Also:");
                for line in &e.notes {
                    println!("  {line}");
                }
            }
            Ok(())
        }
        Command::Scan {
            device,
            source,
            dpi,
            mode,
            format,
            paper,
            engine,
            quality,
            max_size,
            output,
            timeout,
        } => {
            let max_bytes = match &max_size {
                Some(s) => Some(parse_size(s).ok_or_else(|| {
                    anyhow::anyhow!("--max-size: cannot read \"{s}\" (try 2M or 500K)")
                })?),
                None => None,
            };
            if let Some(q) = quality {
                anyhow::ensure!((1..=100).contains(&q), "--quality must be 1-100");
            }
            let format = match (format, &output) {
                (Some(f), _) => match f {
                    FormatArg::Pdf => Format::Pdf,
                    FormatArg::Jpeg => Format::Jpeg,
                    FormatArg::Png => Format::Png,
                },
                (None, Some(p)) => p
                    .extension()
                    .and_then(|e| e.to_str())
                    .and_then(Format::from_extension)
                    .unwrap_or(Format::Pdf),
                (None, None) => Format::Pdf,
            };
            let default_name = format!(
                "scan-{}.{}",
                kagaz_core::localtime::now().file_stamp(),
                format.extension()
            );
            // `-o <folder>` means "in that folder with the default name".
            let path = match output {
                Some(p) if p.is_dir() => p.join(&default_name),
                Some(p) => p,
                None => PathBuf::from(default_name),
            };
            let color = match mode {
                ModeArg::Color => ColorMode::Color,
                ModeArg::Gray => ColorMode::Gray,
                ModeArg::Bw => ColorMode::BlackWhite,
            };
            let req = ScanRequest {
                source: match source {
                    SourceArg::Auto => Source::Auto,
                    SourceArg::Glass => Source::Glass,
                    SourceArg::Feeder => Source::Feeder,
                    SourceArg::Duplex => Source::FeederDuplex,
                },
                dpi,
                color,
                paper: match paper {
                    PaperArg::A4 => Paper::A4,
                    PaperArg::Letter => Paper::Letter,
                    PaperArg::Legal => Paper::Legal,
                    PaperArg::Max => Paper::Max,
                },
                engine: match engine {
                    EngineArg::Driverless => kagaz_core::scan::Engine::Driverless,
                    EngineArg::Driver => kagaz_core::scan::Engine::Driver,
                },
                half_page: false,
                cancel: Default::default(),
            };

            println!("Looking for \"{device}\"...");
            let devices = discover(&DiscoverOptions {
                timeout: Duration::from_secs(timeout),
                ..Default::default()
            })?;
            let d = select_device(&devices, &device)?;
            println!("Scanning from {}", title(d));
            let pages = kagaz_core::scan::scan(d, &req, &mut say_scan_event)?;
            let written = kagaz_core::output::write(
                &pages,
                &OutputOptions {
                    format,
                    color,
                    quality,
                    max_bytes,
                },
                &path,
            )?;
            for w in &written {
                println!(
                    "Saved {} ({} page{}, {})",
                    w.path.display(),
                    w.pages,
                    if w.pages == 1 { "" } else { "s" },
                    human_size(w.bytes)
                );
                if let Some(warning) = &w.warning {
                    println!("  warning: {warning}");
                }
            }
            Ok(())
        }
        Command::Status {
            device,
            timeout,
            json,
        } => {
            let devices = discover(&DiscoverOptions {
                timeout: Duration::from_secs(timeout),
                ..Default::default()
            })?;
            let d = select_device(&devices, &device)?;
            let s = kagaz_core::ipp::status::fetch(d)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&s)?);
                return Ok(());
            }
            print_status(d, &s);
            Ok(())
        }
        Command::Print {
            device,
            file,
            copies,
            sides,
            paper,
            gray,
            pages,
            queue,
            driver,
            dry_run,
            timeout,
        } => {
            anyhow::ensure!(file.is_file(), "{} is not a file", file.display());
            let devices = discover(&DiscoverOptions {
                timeout: Duration::from_secs(timeout),
                ..Default::default()
            })?;
            let d = select_device(&devices, &device)?;
            let req = PrintRequest {
                copies,
                sides: match sides {
                    SidesArg::One => Sides::OneSided,
                    SidesArg::Long => Sides::TwoSidedLongEdge,
                    SidesArg::Short => Sides::TwoSidedShortEdge,
                },
                media: paper.map(|p| {
                    match p {
                        PaperArg::A4 => "iso_a4_210x297mm",
                        PaperArg::Letter => "na_letter_8.5x11in",
                        PaperArg::Legal => "na_legal_8.5x14in",
                        PaperArg::Max => "iso_a4_210x297mm",
                    }
                    .to_string()
                }),
                color: !gray,
                job_name: None,
                pages,
            };
            if let Some(queue) = queue_choice(queue, driver, d)? {
                println!("Printing {} through the \"{queue}\" queue", file.display());
                anyhow::ensure!(
                    !dry_run,
                    "--dry-run asks the printer itself; it cannot be used with a queue"
                );
                let job = kagaz_core::print::system::print_file(&queue, &file, &req)?;
                println!("Handed to the queue as request {job}.");
                return Ok(());
            }
            println!("Printing {} on {}", file.display(), title(d));
            let result = kagaz_core::print::print(d, &file, &req, dry_run, &mut say_print_event)?;
            match result {
                None => println!("Dry run: nothing was sent."),
                Some((id, _)) => {
                    println!("Sent as job {id}. `kagaz status {device}` shows the queue.")
                }
            }
            Ok(())
        }
        Command::Queues { json } => {
            let queues = kagaz_core::print::system::queues()?;
            if json {
                println!("{}", serde_json::to_string_pretty(&queues)?);
            } else if queues.is_empty() {
                println!("This computer has no print queues.");
            } else {
                for q in &queues {
                    println!(
                        "{}{}\n  {}\n  {}",
                        q.name,
                        if q.is_default { "  (default)" } else { "" },
                        q.description,
                        q.target
                    );
                }
            }
            Ok(())
        }
        Command::Copy {
            device,
            to,
            source,
            dpi,
            mode,
            paper,
            fit,
            copies,
            sides,
            queue,
            driver,
            dry_run,
            timeout,
        } => {
            let devices = discover(&DiscoverOptions {
                timeout: Duration::from_secs(timeout),
                ..Default::default()
            })?;
            let scanner = select_device(&devices, &device)?;
            let printer = match &to {
                Some(p) => select_device(&devices, p)?,
                None => scanner,
            };
            let color = match mode {
                ModeArg::Color => ColorMode::Color,
                ModeArg::Gray => ColorMode::Gray,
                ModeArg::Bw => ColorMode::BlackWhite,
            };
            let paper = match paper {
                PaperArg::Max => anyhow::bail!("a copy needs a paper size: a4, letter or legal"),
                p => p,
            };
            let scan_req = ScanRequest {
                source: match source {
                    SourceArg::Auto => Source::Auto,
                    SourceArg::Glass => Source::Glass,
                    SourceArg::Feeder => Source::Feeder,
                    SourceArg::Duplex => Source::FeederDuplex,
                },
                dpi,
                color,
                paper: match paper {
                    PaperArg::Letter => Paper::Letter,
                    PaperArg::Legal => Paper::Legal,
                    _ => Paper::A4,
                },
                engine: if scanner.can_scan_driverless() {
                    kagaz_core::scan::Engine::Driverless
                } else {
                    kagaz_core::scan::Engine::Driver
                },
                half_page: false,
                cancel: Default::default(),
            };
            let print_req = PrintRequest {
                copies,
                sides: match sides {
                    SidesArg::One => Sides::OneSided,
                    SidesArg::Long => Sides::TwoSidedLongEdge,
                    SidesArg::Short => Sides::TwoSidedShortEdge,
                },
                media: Some(
                    match paper {
                        PaperArg::Letter => "na_letter_8.5x11in",
                        PaperArg::Legal => "na_legal_8.5x14in",
                        _ => "iso_a4_210x297mm",
                    }
                    .to_string(),
                ),
                color: color == ColorMode::Color,
                job_name: Some("Kagaz copy".into()),
                pages: None,
            };
            let fit = match fit {
                FitArg::Actual => kagaz_core::print::Fit::ActualSize,
                FitArg::Fill => kagaz_core::print::Fit::FitToPage,
            };
            // Decide where it prints before scanning, so a wrong choice
            // fails before the scanner moves.
            let queue = queue_choice(queue, driver, printer)?;
            anyhow::ensure!(
                queue.is_none() || !dry_run,
                "--dry-run asks the printer itself; it cannot be used with a queue"
            );
            println!("Scanning from {}", title(scanner));
            let pages = kagaz_core::scan::scan(scanner, &scan_req, &mut say_scan_event)?;
            match queue {
                Some(q) => {
                    println!("Printing {} page(s) through the \"{q}\" queue", pages.len());
                    let job = kagaz_core::print::system::print_scans(&q, &pages, &print_req, fit)?;
                    println!("Handed to the queue as request {job}.");
                }
                None => {
                    println!("Printing {} page(s) on {}", pages.len(), title(printer));
                    match kagaz_core::print::print_scans(
                        printer,
                        &pages,
                        &print_req,
                        fit,
                        dry_run,
                        &mut say_print_event,
                    )? {
                        None => println!("Dry run: nothing was printed."),
                        Some((id, _)) => println!("Sent as job {id}."),
                    }
                }
            }
            Ok(())
        }
        Command::Driver {
            device,
            plan: plan_only,
            yes,
            remove,
            download_dir,
            scans_dir,
            timeout,
        } => {
            let devices = discover(&DiscoverOptions {
                timeout: Duration::from_secs(timeout),
                ..Default::default()
            })?;
            let d = select_device(&devices, &device)?;
            let os = kagaz_core::Os::current();
            let entries = drivers::load()?;
            let entry = match drivers::find(&entries, d) {
                Some(e) => e.clone(),
                None => {
                    let is_brother = d
                        .manufacturer
                        .as_deref()
                        .is_some_and(|m| m.eq_ignore_ascii_case("brother"));
                    let model = d.model.clone().unwrap_or_else(|| d.name.clone());
                    let key = drivers::model_key(d.manufacturer.as_deref(), &model);
                    if is_brother && os == kagaz_core::Os::Linux && !key.is_empty() {
                        println!(
                            "No database entry for {}; asking Brother's download server...",
                            title(d)
                        );
                        match drivers::brother::resolve(
                            &key,
                            &model,
                            install::package_kind(os),
                            install::arch(),
                        ) {
                            Ok(Some(e)) => e,
                            Ok(None) => {
                                anyhow::bail!("Brother's server knows no Linux packages for {key}")
                            }
                            Err(e) => anyhow::bail!("could not ask Brother's server: {e}"),
                        }
                    } else {
                        anyhow::bail!(
                            "no driver entry for {} yet; drivers/README.md explains how to add one",
                            title(d)
                        );
                    }
                }
            };
            let mut ctx = install::Context::for_device(d);
            if let Some(dir) = download_dir {
                ctx.download_dir = dir;
            }
            if let Some(dir) = scans_dir {
                ctx.scans_dir = dir;
            }
            let plan = install::plan(&entry, os, &ctx, &title(d))?;
            print_plan(&plan, remove);
            if plan_only {
                return Ok(());
            }
            if !yes {
                print!("Type yes to go ahead: ");
                std::io::Write::flush(&mut std::io::stdout())?;
                let mut answer = String::new();
                std::io::stdin().read_line(&mut answer)?;
                if answer.trim() != "yes" {
                    println!("Nothing done.");
                    return Ok(());
                }
            }
            let mut report = |e: install::Event| match e {
                install::Event::Downloading { name, bytes } => println!(
                    "  downloading {name}{}...",
                    bytes
                        .map(|b| format!(" ({})", human_size(b)))
                        .unwrap_or_default()
                ),
                install::Event::Verified { name, cached } => println!(
                    "  {name}: checksum matches{}",
                    if cached { " (already downloaded)" } else { "" }
                ),
                install::Event::Unverified { name } => {
                    println!(
                        "  {name}: no checksum on record; trusting the vendor's server over TLS"
                    )
                }
                install::Event::AdminStep => println!("  asking for administrator rights..."),
                install::Event::UserStep => println!("  finishing as your user..."),
                install::Event::Done => println!("Done."),
            };
            if remove {
                install::remove(&plan, &mut report)?;
            } else {
                install::install(&plan, &mut report)?;
                println!("Run `kagaz explain {device}` to see what changed.");
            }
            Ok(())
        }
        Command::ScanButton {
            device,
            action,
            dir,
            format,
            mode,
        } => scan_button(device, &action, dir, format, mode),
        Command::ButtonSettings { set, reset, json } => {
            use kagaz_core::scan::button_settings as bs;
            if !bs::available() {
                anyhow::bail!(
                    "Brother's scan-key tool is not installed here; `kagaz driver <device>` installs it"
                );
            }
            if let Some(which) = reset {
                let actions: Vec<&str> = if which == "all" {
                    bs::ACTIONS.to_vec()
                } else {
                    vec![which.as_str()]
                };
                for a in actions {
                    bs::reset(a)?;
                }
            }
            if !set.is_empty() {
                let action = set[0].as_str();
                bs::check_action(action)?;
                let mut cur = bs::get(action);
                for kv in &set[1..] {
                    let (k, v) = kv
                        .split_once('=')
                        .ok_or_else(|| anyhow::anyhow!("expected KEY=VALUE, got \"{kv}\""))?;
                    match k {
                        "resolution" | "dpi" => cur.resolution = v.parse()?,
                        "size" | "paper" => cur.size = v.to_string(),
                        "duplex" => {
                            cur.duplex =
                                matches!(v.to_ascii_lowercase().as_str(), "on" | "yes" | "true")
                        }
                        other => anyhow::bail!(
                            "unknown setting \"{other}\"; use resolution, size or duplex"
                        ),
                    }
                }
                bs::set(action, cur.resolution, cur.duplex, &cur.size)?;
            }
            let all = bs::get_all();
            if json {
                println!("{}", serde_json::to_string_pretty(&all)?);
                return Ok(());
            }
            println!("Scan button on this computer (Brother scan-key tool):");
            for a in &all {
                println!(
                    "  {:<6} {} dpi, {}, {}   [{}]",
                    a.action,
                    a.resolution,
                    a.size,
                    if a.duplex { "both sides" } else { "one side" },
                    match a.origin {
                        bs::Origin::User => format!("your setting, {}", a.user_file.display()),
                        bs::Origin::System => "Brother's default".to_string(),
                        bs::Origin::BuiltIn => "built-in default (no settings file)".to_string(),
                    }
                );
            }
            println!("Change: kagaz button-settings --set image resolution=300 size=A4 duplex=off");
            println!("Back to Brother's default: kagaz button-settings --reset image");
            Ok(())
        }
        Command::Tapo(cmd) => tapo_command(cmd),
        Command::Xiaomi(cmd) => xiaomi_command(cmd),
        Command::Cameras { port } => cameras_serve(port),
        Command::Intercom(cmd) => intercom_command(cmd),
        Command::Identify { device, timeout } => {
            let devices = discover(&DiscoverOptions {
                timeout: Duration::from_secs(timeout),
                ..Default::default()
            })?;
            let d = select_device(&devices, &device)?;
            kagaz_core::ipp::status::identify(d)?;
            println!("{} should be flashing its display now.", title(d));
            Ok(())
        }
        Command::Fans {
            seconds,
            no_scan,
            read,
            json,
        } => fans::list(seconds, no_scan, read, json),
        Command::Fan { fan, action } => fans::fan(&fan, action),
        Command::Lights { seconds } => lights::list(seconds),
        Command::Light { light, to, bluetooth } => lights::light(&light, &to, bluetooth),
        Command::LightLogin { email, country, room } => lights::login(&email, &country, &room),
        Command::Rooms { action } => fans::rooms(action),
        Command::Remote { action } => remote::run(action),
        Command::Tvs { action: Some(a), .. } => tv::settings(a),
        Command::Tvs { action: None, seconds, direct, json } => tv::list(seconds, direct, json),
        Command::Tv { tv: name, action } => tv::tv(&name, action),
    }
}

fn print_status(d: &Device, s: &PrinterStatus) {
    let model = s
        .make_and_model
        .clone()
        .or_else(|| s.info.clone())
        .unwrap_or_else(|| title(d));
    let addr = d
        .addresses
        .first()
        .map(|a| format!(" at {a}"))
        .unwrap_or_default();
    println!("{model} ({}){addr}", s.name);
    if let Some(loc) = &s.location {
        println!("  location   {loc}");
    }
    let mut state = s.state.label().to_string();
    if !s.accepting_jobs {
        state.push_str(", not accepting jobs");
    }
    match s.queued_jobs {
        0 => state.push_str(", nothing queued"),
        1 => state.push_str(", 1 job queued"),
        n => state.push_str(&format!(", {n} jobs queued")),
    }
    println!("  state      {state}");
    for r in &s.reasons {
        let sev = match r.severity.as_str() {
            "error" => "problem",
            "warning" => "warning",
            "report" => "note",
            _ => "note",
        };
        println!("  {sev:<10} {}", r.text);
    }
    if let Some(m) = &s.message {
        println!("  message    {m}");
    }
    for sup in &s.supplies {
        let level = match sup.level {
            Some(l) => format!("{l}%"),
            None => "level unknown".to_string(),
        };
        let low = sup
            .low_at
            .map(|l| format!(" (low at {l}%)"))
            .unwrap_or_default();
        println!("  {:<10} {} {level}{low}", sup.kind, sup.name);
    }
    if !s.media_ready.is_empty() {
        let names: Vec<String> = s
            .media_ready
            .iter()
            .map(|m| kagaz_core::ipp::status::media_name(m))
            .collect();
        println!("  paper      {} loaded", names.join(", "));
    }
    let mut prints = vec![if s.color { "colour" } else { "black and white" }.to_string()];
    if let Some(ppm) = s.pages_per_minute {
        prints.push(format!("{ppm} pages/min"));
    }
    if s.duplex {
        prints.push("two-sided".into());
    }
    if let Some(dpi) = s.max_dpi {
        prints.push(format!("up to {dpi} dpi"));
    }
    println!("  prints     {}", prints.join(", "));
    let formats: Vec<&str> = s
        .document_formats
        .iter()
        .map(|f| match f.as_str() {
            "image/pwg-raster" => "PWG Raster (IPP Everywhere)",
            "image/urf" => "Apple Raster (AirPrint)",
            "application/pdf" => "PDF",
            "application/postscript" => "PostScript",
            "application/octet-stream" => "raw",
            "image/jpeg" => "JPEG",
            other => other,
        })
        .collect();
    if !formats.is_empty() {
        println!("  accepts    {}", formats.join(", "));
    }
    if let Some(up) = s.up_time {
        let (h, m) = (up / 3600, up % 3600 / 60);
        println!(
            "  on for     {}",
            if h > 0 {
                format!("{h} h {m} min")
            } else {
                format!("{m} min")
            }
        );
    }
    for j in &s.jobs {
        println!(
            "  job {:<6} {} ({}, {}{})",
            j.id,
            if j.name.is_empty() {
                "untitled"
            } else {
                &j.name
            },
            j.state,
            j.user,
            j.impressions_completed
                .map(|n| format!(", {n} pages done"))
                .unwrap_or_default()
        );
    }
    if let Some(url) = &s.more_info {
        println!("  web page   {url}");
    }
}

fn print_plan(p: &install::Plan, remove: bool) {
    println!(
        "{} for {}",
        if remove {
            "Removing the driver"
        } else {
            "Driver"
        },
        p.device
    );
    println!("  entry      {}", p.source);
    for n in &p.notes {
        println!("  note       {n}");
    }
    let show = |heading: &str, script: &str| {
        if script.trim().is_empty() {
            return;
        }
        println!("{heading}");
        for l in script.lines().filter(|l| *l != "set -e") {
            println!("    {l}");
        }
    };
    if remove {
        show("Will run as administrator:", &p.remove_script);
        show("Then as you:", &p.remove_user_script);
        return;
    }
    if !p.packages.is_empty() {
        println!("Packages (kept under {}):", p.download_dir.display());
        for pk in &p.packages {
            println!(
                "    {:<14} {}  {}{}{}",
                pk.name,
                pk.url,
                pk.size.map(human_size).unwrap_or_default(),
                if pk.sha256.is_some() {
                    "  checksum pinned"
                } else {
                    "  NO checksum on record"
                },
                if p.already_installed.contains(&pk.name) {
                    "  (already installed)"
                } else {
                    ""
                }
            );
        }
    }
    show("Will run as administrator:", &p.admin_script);
    show("Then as you:", &p.user_script);
}

/// The Scan-button handler: everything it does is logged to the cache
/// folder and reported with a desktop notification, since nobody is
/// watching a terminal when the printer's button is pressed.
fn scan_button(
    device: Vec<String>,
    action: &str,
    dir: Option<PathBuf>,
    format: Option<FormatArg>,
    mode: ModeArg,
) -> Result<()> {
    let format = format.unwrap_or(if action == "image" {
        FormatArg::Jpeg
    } else {
        FormatArg::Pdf
    });
    let dir = dir.unwrap_or_else(kagaz_core::paths::scans_dir);
    let cache = kagaz_core::paths::cache_dir();
    let _ = std::fs::create_dir_all(&cache);
    let log_path = cache.join("scan-button.log");
    let log = |line: &str| {
        let t = kagaz_core::localtime::now();
        let text = format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02} {line}\n",
            t.year, t.month, t.day, t.hour, t.minute, t.second
        );
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
        {
            let _ = std::io::Write::write_all(&mut f, text.as_bytes());
        }
        println!("{line}");
    };
    let notify = |summary: &str, body: &str| {
        let _ = std::process::Command::new("notify-send")
            .args(["-i", "scanner", summary, body])
            .status();
    };
    // The listener appends the SANE device name and then the model name;
    // Brother's own script uses only the first.
    let device_name: String = device
        .iter()
        .map(|a| a.trim().to_string())
        .find(|a| a.contains(':'))
        .or_else(|| device.first().map(|a| a.trim().to_string()))
        .unwrap_or_default();
    let settings = kagaz_core::scan::vendor::brother_settings(action);
    log(&format!(
        "button pressed ({action}), device \"{device_name}\" (args {:?}), {} dpi, {}, saving to {}",
        device,
        settings.resolution,
        if settings.duplex {
            "feeder both sides"
        } else {
            "flatbed"
        },
        dir.display()
    ));
    let result = (|| -> Result<Vec<kagaz_core::output::Written>> {
        anyhow::ensure!(!device_name.is_empty(), "no scanner device name was passed");
        std::fs::create_dir_all(&dir)?;
        let work = std::env::temp_dir().join(format!("kagaz-button-{}", std::process::id()));
        std::fs::create_dir_all(&work)?;
        let pulled = kagaz_core::scan::vendor::brother_pull(&device_name, &settings, &work)
            .and_then(|files| {
                kagaz_core::scan::vendor::pages_from_files(&files, settings.resolution)
            });
        let _ = std::fs::remove_dir_all(&work);
        let pages = pulled?;
        let format = match format {
            FormatArg::Pdf => Format::Pdf,
            FormatArg::Jpeg => Format::Jpeg,
            FormatArg::Png => Format::Png,
        };
        let color = match mode {
            ModeArg::Color => ColorMode::Color,
            ModeArg::Gray => ColorMode::Gray,
            ModeArg::Bw => ColorMode::BlackWhite,
        };
        let stamp = kagaz_core::localtime::now().file_stamp();
        let mut path = dir.join(format!("scan-{stamp}.{}", format.extension()));
        let mut n = 1;
        while path.exists() {
            n += 1;
            path = dir.join(format!("scan-{stamp} ({n}).{}", format.extension()));
        }
        Ok(kagaz_core::output::write(
            &pages,
            &OutputOptions {
                format,
                color,
                quality: None,
                max_bytes: None,
            },
            &path,
        )?)
    })();
    match result {
        Ok(written) => {
            let names: Vec<String> = written
                .iter()
                .map(|w| {
                    format!(
                        "{} ({} page{}, {})",
                        w.path.display(),
                        w.pages,
                        if w.pages == 1 { "" } else { "s" },
                        human_size(w.bytes)
                    )
                })
                .collect();
            log(&format!("saved {}", names.join(", ")));
            notify("Scan saved", &names.join("\n"));
            Ok(())
        }
        Err(e) => {
            log(&format!("failed: {e}"));
            notify("Scan failed", &e.to_string());
            Err(e)
        }
    }
}

fn prompt(label: &str) -> Result<String> {
    print!("{label}");
    std::io::Write::flush(&mut std::io::stdout())?;
    let mut s = String::new();
    std::io::stdin().read_line(&mut s)?;
    Ok(s.trim().to_string())
}

/// Read a password without echoing it (Unix); plain input elsewhere.
fn prompt_secret(label: &str) -> Result<String> {
    #[cfg(unix)]
    {
        use std::os::unix::io::AsRawFd;
        let fd = std::io::stdin().as_raw_fd();
        let mut term: libc::termios = unsafe { std::mem::zeroed() };
        // SAFETY: tcgetattr/tcsetattr only read and write the termios we own.
        let is_tty = unsafe { libc::tcgetattr(fd, &mut term) } == 0;
        if is_tty {
            let saved = term;
            term.c_lflag &= !libc::ECHO;
            unsafe { libc::tcsetattr(fd, libc::TCSANOW, &term) };
            let r = prompt(label);
            unsafe { libc::tcsetattr(fd, libc::TCSANOW, &saved) };
            println!();
            return r;
        }
    }
    prompt(label)
}

fn tapo_command(cmd: TapoCommand) -> Result<()> {
    use kagaz_core::cameras::tapo::{self, CloudError, Session};
    let path = Session::default_path();
    match cmd {
        TapoCommand::Login { email, no_local } => {
            let email = match email {
                Some(e) => e,
                None => prompt("TP-Link account email: ")?,
            };
            let password = prompt_secret("Password (not shown): ")?;
            let mut session = Session::begin(&email);
            match session.do_login(&password) {
                Ok(()) => {}
                Err(CloudError::MfaRequired { types, .. }) => {
                    let names = |t: &u32| match t {
                        1 => "push to the Tapo app",
                        2 => "email",
                        _ => "unknown",
                    };
                    println!(
                        "This account asks for a second factor; it supports: {}.",
                        types
                            .iter()
                            .map(|t| format!("{t} ({})", names(t)))
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                    let mfa_type = if types.contains(&tapo::cloud::MFA_EMAIL) || types.is_empty() {
                        tapo::cloud::MFA_EMAIL
                    } else {
                        types[0]
                    };
                    let used = session.send_mfa_code(mfa_type, &password)?;
                    if mfa_type == tapo::cloud::MFA_EMAIL {
                        println!("TP-Link accepted the request on {used}; the code should arrive by email (check spam too). If instead the Tapo app on your phone shows a code or an approval, use that.");
                    } else {
                        println!("TP-Link accepted the request on {used}; check the Tapo app on your phone for the code.");
                    }
                    let code = prompt("Code: ")?;
                    session.submit_mfa(&code, mfa_type)?;
                }
                Err(e) => return Err(e.into()),
            }
            if !no_local {
                session.local_password = password.clone();
            }
            session.save(&path)?;
            println!(
                "Logged in. Session kept in {} (readable only by you).",
                path.display()
            );
            let cams = session.cameras()?;
            println!(
                "{} camera{} on the account:",
                cams.len(),
                if cams.len() == 1 { "" } else { "s" }
            );
            for c in &cams {
                println!("  {}  ({}, {})", c.name, c.model, c.device_id);
            }
            Ok(())
        }
        TapoCommand::Logout => {
            match std::fs::remove_file(&path) {
                Ok(()) => println!("Forgot the session at {}.", path.display()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => println!("No saved session."),
                Err(e) => return Err(e.into()),
            }
            Ok(())
        }
        TapoCommand::Cameras { json } => {
            let session = load_tapo_session(&path)?;
            let cams = session.cameras()?;
            if json {
                println!("{}", serde_json::to_string_pretty(&cams)?);
                return Ok(());
            }
            for c in &cams {
                println!("{}  ({}, {})", c.name, c.model, c.device_id);
            }
            Ok(())
        }
        TapoCommand::Record {
            camera,
            seconds,
            output,
            resolution,
        } => {
            let session = load_tapo_session(&path)?;
            let cams = session.cameras()?;
            let cam = find_camera(&cams, &camera)?;
            let track = format!("preview-{}", cam.device_id);
            println!("Asking TP-Link's relay for {}...", cam.name);
            let relay = tapo::request_relay(
                &session,
                &cam.device_id,
                &cam.app_server,
                &track,
                &resolution,
            )?;
            let out = output.unwrap_or_else(|| {
                PathBuf::from(format!(
                    "tapo-{}-{}.ts",
                    cam.name.replace(|c: char| !c.is_alphanumeric(), "-"),
                    kagaz_core::localtime::now().file_stamp()
                ))
            });
            let mut file = std::fs::File::create(&out)?;
            let start = std::time::Instant::now();
            let mut parts = 0u64;
            println!("Streaming for {seconds} s...");
            let total = tapo::stream_preview(
                &relay,
                &session.terminal_uuid,
                &track,
                &resolution,
                &mut |chunk| {
                    let _ = std::io::Write::write_all(&mut file, chunk);
                    parts += 1;
                    if parts == 1 {
                        println!(
                            "  first video arrived after {:.1} s",
                            start.elapsed().as_secs_f32()
                        );
                    }
                    start.elapsed().as_secs() < seconds
                },
            )?;
            println!(
                "Saved {} ({}, {parts} parts)",
                out.display(),
                human_size(total)
            );
            Ok(())
        }
        TapoCommand::Recordings {
            camera,
            date,
            days,
            json,
        } => {
            use kagaz_core::cameras::tapo::recordings::{self, Recordings};
            let session = load_tapo_session(&path)?;
            let cams = session.cameras()?;
            let cam = find_camera(&cams, &camera)?;
            let rec = Recordings::new(&session, cam);
            let offset = rec.utc_offset_minutes()?;
            let card = rec.sd_card()?;
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            let today = recordings::day_of(now, offset);
            let first = recordings::day_of(now - i64::from(days) * 86_400, offset);
            let dates = rec.dates(&first, &today)?;
            let day = date
                .map(|d| d.chars().filter(|c| c.is_ascii_digit()).collect::<String>())
                .unwrap_or(today.clone());
            let clips = rec.clips(&day)?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "camera": cam.name,
                        "utc_offset_minutes": offset,
                        "sd_card": card,
                        "dates": dates,
                        "date": recordings::dash_date(&day),
                        "clips": clips,
                    }))?
                );
                return Ok(());
            }
            let sign = if offset < 0 { '-' } else { '+' };
            println!(
                "{} (clock UTC{sign}{:02}:{:02})",
                cam.name,
                offset.abs() / 60,
                offset.abs() % 60
            );
            if card.usable() {
                println!(
                    "SD card: {} free of {}{}",
                    human_size(card.free_bytes),
                    human_size(card.total_bytes),
                    if card.loop_recording {
                        ", oldest footage overwritten when full"
                    } else {
                        ""
                    }
                );
            } else {
                println!("SD card: {}", card.state);
            }
            if dates.is_empty() {
                println!("No footage in the last {days} days.");
            } else {
                println!(
                    "Days with footage (last {days}): {}",
                    dates
                        .iter()
                        .map(|d| recordings::dash_date(d))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
            println!("Clips on {}:", recordings::dash_date(&day));
            if clips.is_empty() {
                println!("  none");
            }
            for c in &clips {
                println!(
                    "  {}  to {}  ({} min, {})",
                    recordings::format_time(c.start, offset),
                    &recordings::format_time(c.end, offset)[11..],
                    c.seconds() / 60,
                    match c.video_type {
                        1 => "continuous",
                        2 => "event",
                        _ => "recording",
                    }
                );
            }
            Ok(())
        }
        TapoCommand::Fetch {
            cameras,
            except,
            date,
            from,
            to,
        } => fetch_recordings(
            &path,
            &cameras,
            &except,
            &date,
            from.as_deref(),
            to.as_deref(),
        ),
        TapoCommand::Nightly {
            cameras,
            except,
            footage,
            window,
            clock_minutes,
            catch_up_days,
        } => nightly(
            &path,
            &cameras,
            &except,
            &footage,
            &window,
            clock_minutes,
            catch_up_days,
        ),
        TapoCommand::Download {
            camera,
            from,
            to,
            output,
            ts,
        } => {
            use kagaz_core::cameras::tapo::recordings::{self, Recordings};
            use kagaz_core::cameras::tapo::{download, TsServer};
            use kagaz_core::extras::go2rtc;
            let session = load_tapo_session(&path)?;
            let cams = session.cameras()?;
            let cam = find_camera(&cams, &camera)?;
            let rec = Recordings::new(&session, cam);
            let offset = rec.utc_offset_minutes()?;
            let start = recordings::parse_time(&from, offset)
                .ok_or_else(|| anyhow::anyhow!("--from must be \"YYYY-MM-DD HH:MM\""))?;
            let end = if let Some(mins) = to.trim().strip_prefix('+') {
                start + mins.trim().parse::<i64>().context("--to +MM")? * 60
            } else {
                recordings::parse_time(&to, offset)
                    .ok_or_else(|| anyhow::anyhow!("--to must be \"YYYY-MM-DD HH:MM\" or +MM"))?
            };
            if end <= start {
                anyhow::bail!("--to must be after --from");
            }
            let stamp = recordings::format_time(start, offset)
                .replace(' ', "-")
                .replace(':', "");
            let safe = cam.name.replace(|c: char| !c.is_alphanumeric(), "-");
            let out = output.unwrap_or_else(|| {
                PathBuf::from(format!("{safe}-{stamp}.{}", if ts { "ts" } else { "mp4" }))
            });
            println!(
                "{}: {} to {} ({} min)",
                cam.name,
                recordings::format_time(start, offset),
                recordings::format_time(end, offset),
                (end - start) / 60
            );
            let began = std::time::Instant::now();
            let total = if ts {
                let mut file = std::fs::File::create(&out)?;
                let mut last = std::time::Instant::now();
                let mut total = 0u64;
                rec.pull(start, end, &mut |chunk| {
                    total += chunk.len() as u64;
                    let _ = std::io::Write::write_all(&mut file, chunk);
                    if last.elapsed().as_secs() >= 2 {
                        last = std::time::Instant::now();
                        print!("\r  {} received...", human_size(total));
                        let _ = std::io::Write::flush(&mut std::io::stdout());
                    }
                    true
                })
                .map_err(|e| {
                    if e.is_busy() {
                        anyhow::anyhow!("the camera is already sending a recording to someone; try again in a moment")
                    } else {
                        anyhow::Error::from(e)
                    }
                })?
            } else {
                let mut progress = |p: download::Progress| {
                    let download::Progress::Bytes(b) = p;
                    print!("\r  {} received...", human_size(b));
                    let _ = std::io::Write::flush(&mut std::io::stdout());
                    true
                };
                // Sound needs ffmpeg (an extra, fetched once); without it the
                // engine writes the picture only.
                let ffmpeg_binary = kagaz_core::extras::ffmpeg::ensure(&mut |e| match e {
                    go2rtc::Event::Downloading { bytes } => println!(
                        "Downloading ffmpeg for the sound ({}), once...",
                        human_size(bytes)
                    ),
                    go2rtc::Event::Verified => println!("  checksum matches"),
                    go2rtc::Event::Ready(_) => {}
                });
                match ffmpeg_binary {
                    Ok(ffmpeg_binary) => download::save_span_with_sound(
                        &session,
                        cam,
                        start,
                        end,
                        &out,
                        &ffmpeg_binary,
                        &mut progress,
                    )?,
                    Err(e) => {
                        eprintln!("No ffmpeg ({e}); saving the picture only.");
                        let server = TsServer::start(session.clone(), cams.clone(), 0)?;
                        let binary = go2rtc::ensure(&mut |e| match e {
                            go2rtc::Event::Downloading { bytes } => println!(
                                "Downloading the video engine go2rtc {} ({})...",
                                go2rtc::VERSION,
                                human_size(bytes)
                            ),
                            go2rtc::Event::Verified => println!("  checksum matches"),
                            go2rtc::Event::Ready(_) => {}
                        })?;
                        let engine = go2rtc::Engine::start(&binary, 0, &[])?;
                        server.set_engine_port(engine.api_port);
                        download::save_span(&server, &engine, cam, start, end, &out, &mut progress)?
                    }
                }
            };
            println!(
                "\rSaved {} ({}) in {:.0} s",
                out.display(),
                human_size(total),
                began.elapsed().as_secs_f32()
            );
            Ok(())
        }
    }
}

/// `kagaz tapo fetch`: whole clips of one day into the recordings folder,
/// one worker per camera (a camera sends one recording at a time).
fn fetch_recordings(
    session_path: &std::path::Path,
    wanted: &[String],
    except: &[String],
    date: &str,
    from: Option<&str>,
    to: Option<&str>,
) -> Result<()> {
    let session = load_tapo_session(session_path)?;
    let cams = chosen_cameras(&session, wanted, except)?;
    let day: String = date.chars().filter(|c| c.is_ascii_digit()).collect();
    if day.len() != 8 {
        anyhow::bail!("--date must be YYYY-MM-DD");
    }
    let root = kagaz_core::paths::recordings_dir();
    println!("Recordings folder: {}", root.display());
    report_salvage(&root);
    let (from_s, to_s) = (
        from.map(time_of_day).transpose()?.unwrap_or(0),
        to.map(time_of_day).transpose()?.unwrap_or(86_400),
    );
    let started = std::time::Instant::now();
    let workers: Vec<_> = cams
        .into_iter()
        .map(|cam| {
            let (session, root, day) = (session.clone(), root.clone(), day.clone());
            std::thread::spawn(move || {
                let got = fetch_camera_day(&session, &cam, &root, &day, (from_s, to_s), None);
                (cam.name, got)
            })
        })
        .collect();
    println!();
    let mut total = 0;
    for w in workers {
        if let Ok((name, got)) = w.join() {
            total += got.bytes;
            println!(
                "{name}: {} fetched ({}), {} already here, {} failed",
                got.fetched,
                human_size(got.bytes),
                got.skipped,
                got.problems.len()
            );
        }
    }
    println!(
        "Done in {:.0} min, {} in all.",
        started.elapsed().as_secs_f32() / 60.0,
        human_size(total)
    );
    Ok(())
}

/// The cameras asked for (all when none), less the ones left out.
fn chosen_cameras(
    session: &kagaz_core::cameras::tapo::Session,
    wanted: &[String],
    except: &[String],
) -> Result<Vec<kagaz_core::cameras::tapo::Camera>> {
    let all = session.cameras()?;
    let mut cams: Vec<kagaz_core::cameras::tapo::Camera> = if wanted.is_empty() {
        all.clone()
    } else {
        wanted
            .iter()
            .map(|w| find_camera(&all, w).cloned())
            .collect::<Result<_>>()?
    };
    for x in except {
        let skip = find_camera(&all, x)?.device_id.clone();
        cams.retain(|c| c.device_id != skip);
    }
    Ok(cams)
}

/// Keep what downloads cut off last time had brought, and say so.
fn report_salvage(root: &std::path::Path) {
    for e in kagaz_core::cameras::tapo::cache::salvage(root) {
        println!(
            "Kept {:.0} s ({}) of an unfinished download from {}",
            e.seconds,
            human_size(e.bytes),
            e.path.display()
        );
    }
}

/// "HH:MM" as seconds into the day ("24:00" is the day's end).
fn time_of_day(t: &str) -> Result<i64> {
    let (h, m) = t
        .split_once(':')
        .ok_or_else(|| anyhow::anyhow!("times are HH:MM, not {t:?}"))?;
    let secs = h.trim().parse::<i64>()? * 3600 + m.trim().parse::<i64>()? * 60;
    if !(0..=86_400).contains(&secs) {
        anyhow::bail!("{t:?} is not a time of day");
    }
    Ok(secs)
}

/// "HH:MM-HH:MM" as two times of day.
fn time_range(t: &str) -> Result<(i64, i64)> {
    let (a, b) = t
        .split_once('-')
        .ok_or_else(|| anyhow::anyhow!("ranges are HH:MM-HH:MM, not {t:?}"))?;
    let (a, b) = (time_of_day(a)?, time_of_day(b)?);
    if b <= a {
        anyhow::bail!("{t:?} ends before it starts");
    }
    Ok((a, b))
}

#[derive(Default)]
struct Fetched {
    bytes: u64,
    fetched: usize,
    skipped: usize,
    problems: Vec<String>,
    /// Every wanted clip of the day is on disk.
    complete: bool,
}

/// Copy one camera's clips of a day (`YYYYMMDD`, between two times of day
/// on its clock) into the recordings folder, resuming what earlier tries
/// brought. With a deadline it stops there, keeping what arrived.
fn fetch_camera_day(
    session: &kagaz_core::cameras::tapo::Session,
    cam: &kagaz_core::cameras::tapo::Camera,
    root: &std::path::Path,
    day: &str,
    (from_s, to_s): (i64, i64),
    deadline: Option<std::time::Instant>,
) -> Fetched {
    use kagaz_core::cameras::tapo::cache;
    use kagaz_core::cameras::tapo::recordings::{self, Recordings};
    let rec = Recordings::new(session, cam);
    let dashed = recordings::dash_date(day);
    let say = |m: &str| println!("[{}] {m}", cam.name);
    let late = || deadline.is_some_and(|d| std::time::Instant::now() >= d);
    const LATE: &str = "the download window has ended";
    let mut out = Fetched::default();
    let attempt = |what: &str, f: &mut dyn FnMut() -> std::result::Result<(), String>| {
        let mut last = String::new();
        for n in 0..6u64 {
            if n > 0 {
                std::thread::sleep(std::time::Duration::from_secs(5 * n));
            }
            if late() {
                return Err(format!("{what}: {LATE}"));
            }
            match f() {
                Ok(()) => return Ok(()),
                Err(e) => last = e,
            }
        }
        Err(format!("{what}: {last}"))
    };
    let mut offset = 0;
    let mut clips = Vec::new();
    if let Err(e) = attempt("recording list", &mut || {
        offset = rec.utc_offset_minutes().map_err(|e| e.to_string())?;
        clips = rec.clips(day).map_err(|e| e.to_string())?;
        Ok(())
    }) {
        say(&e);
        out.problems.push(e);
        return out;
    }
    let day_start = recordings::day_start(day, offset).unwrap_or(0);
    let wanted: Vec<_> = clips
        .into_iter()
        .filter(|c| c.end > day_start + from_s && c.start < day_start + to_s)
        .collect();
    say(&format!("{dashed}: {} clips to fetch", wanted.len()));
    for c in &wanted {
        if cache::has_span(root, &cam.device_id, c.start, c.end) {
            out.skipped += 1;
            continue;
        }
        if late() {
            out.problems.push(LATE.into());
            break;
        }
        let label = format!(
            "{} to {}",
            recordings::format_time(c.start, offset),
            &recordings::format_time(c.end, offset)[11..]
        );
        let mut got = 0u64;
        let r = attempt(&label, &mut || {
            // Resume after whatever earlier attempts already brought
            // (two seconds back, so the camera's start frame overlaps).
            let done = cache::covered_until(root, &cam.device_id, c.start, c.end);
            if done >= c.end - 1 {
                return Ok(());
            }
            let from = if done > c.start { done - 2 } else { c.start };
            let mut w =
                cache::Writer::create(root, &cam.device_id, &dashed, from, c.end, from == c.start)
                    .map_err(|e| e.to_string())?;
            let mut werr = None;
            let pulled = rec.pull(from, c.end, &mut |chunk| {
                if let Err(e) = w.write(chunk) {
                    werr = Some(e.to_string());
                    return false;
                }
                !late()
            });
            if let Some(e) = werr {
                return Err(e);
            }
            // Keep what arrived even when the attempt failed: the next one resumes after it.
            let n = match pulled {
                Ok(n) => n,
                Err(e) => {
                    if let Ok(Some(entry)) = w.finish(false) {
                        got += entry.bytes;
                    }
                    return Err(if e.is_busy() {
                        "the camera is busy sending a recording to someone else".to_string()
                    } else {
                        format!("{e}; resuming")
                    });
                }
            };
            match w.finish(false).map_err(|e| e.to_string())? {
                Some(entry) if entry.complete => {
                    got += n;
                    Ok(())
                }
                Some(entry) => {
                    got += entry.bytes;
                    Err(format!(
                        "stopped after {:.0} of {} s; resuming",
                        entry.seconds,
                        entry.end - entry.start
                    ))
                }
                None => Err("nothing arrived".into()),
            }
        });
        match r {
            Ok(()) => {
                out.bytes += got;
                out.fetched += 1;
                say(&format!("{label}: {}", human_size(got)));
                // Ready to play in the window at once (an MP4 beside it).
                if let Ok(ffmpeg) = kagaz_core::extras::ffmpeg::ensure(&mut |_| {}) {
                    for e in cache::list(root, &cam.device_id)
                        .into_iter()
                        .filter(|e| e.start < c.end && e.covered_end() > c.start)
                    {
                        let _ = cache::ensure_mp4(&e, &ffmpeg);
                    }
                }
            }
            Err(e) => {
                out.bytes += got;
                say(&e);
                out.problems.push(e);
            }
        }
    }
    out.complete = out.problems.is_empty();
    out
}

/// The recorder loop: see `TapoCommand::Nightly`.
fn nightly(
    session_path: &std::path::Path,
    wanted: &[String],
    except: &[String],
    footage: &str,
    window: &str,
    clock_minutes: u64,
    catch_up_days: u32,
) -> Result<()> {
    use std::time::{Duration, Instant};
    let footage = time_range(footage)?;
    let (open_at, close_at) = time_range(window)?;
    let mut session = load_tapo_session(session_path)?;
    let refresh = |session: &mut kagaz_core::cameras::tapo::Session| -> Result<()> {
        session.refresh()?;
        session.save(session_path)?;
        Ok(())
    };
    let cams = chosen_cameras(&session, wanted, except)?;
    let root = kagaz_core::paths::recordings_dir();
    report_salvage(&root);
    let stamp = || {
        let t = kagaz_core::localtime::now();
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            t.year, t.month, t.day, t.hour, t.minute, t.second
        )
    };
    println!(
        "{} recorder for {}: footage {}, downloads {window} each day, clock check every {clock_minutes} min; folder {}",
        stamp(),
        cams.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", "),
        footage_text(footage),
        root.display()
    );
    // The login is renewed twice a day, and whenever the cloud refuses it.
    let mut refreshed = Instant::now();
    let mut refused = false;
    let mut next_watch = Instant::now();
    let mut done_night = String::new();
    loop {
        if refused || refreshed.elapsed() > Duration::from_secs(12 * 3600) {
            refused = false;
            match refresh(&mut session) {
                Ok(()) => refreshed = Instant::now(),
                Err(e) => println!("{} could not refresh the login: {e}", stamp()),
            }
        }
        if clock_minutes > 0 && Instant::now() >= next_watch {
            next_watch = Instant::now() + Duration::from_secs(clock_minutes * 60);
            refused = watch_clocks(&session, &cams, &root, &stamp);
        }
        let t = kagaz_core::localtime::now();
        let today = format!("{:04}{:02}{:02}", t.year, t.month, t.day);
        let now_s = i64::from(t.hour * 3600 + t.minute * 60 + t.second);
        if (open_at..close_at).contains(&now_s) && done_night != today {
            done_night = today.clone();
            let deadline = Instant::now() + Duration::from_secs((close_at - now_s) as u64);
            println!("{} download window open until {window}", stamp());
            night(
                &session,
                &cams,
                &root,
                &today,
                footage,
                catch_up_days,
                deadline,
            );
            println!("{} download window done", stamp());
        }
        std::thread::sleep(Duration::from_secs(30));
    }
}

fn footage_text((a, b): (i64, i64)) -> String {
    format!(
        "{:02}:{:02}-{:02}:{:02}",
        a / 3600,
        a % 3600 / 60,
        b / 3600,
        b % 3600 / 60
    )
}

/// One night: today's footage first, then earlier days left unfinished, all
/// cameras side by side, until the deadline.
fn night(
    session: &kagaz_core::cameras::tapo::Session,
    cams: &[kagaz_core::cameras::tapo::Camera],
    root: &std::path::Path,
    today: &str,
    footage: (i64, i64),
    catch_up_days: u32,
    deadline: std::time::Instant,
) {
    use kagaz_core::cameras::tapo::recordings;
    let Some(today_start) = recordings::day_start(today, 0) else {
        return;
    };
    let days: Vec<String> = (0..=i64::from(catch_up_days))
        .map(|back| recordings::day_of(today_start - back * 86_400, 0))
        .collect();
    std::thread::scope(|scope| {
        for cam in cams {
            let days = &days;
            scope.spawn(move || {
                for day in days {
                    if std::time::Instant::now() >= deadline {
                        break;
                    }
                    let got = fetch_camera_day(session, cam, root, day, footage, Some(deadline));
                    if got.fetched > 0 || !got.problems.is_empty() {
                        println!(
                            "[{}] {}: {} fetched ({}), {} already here, {}",
                            cam.name,
                            recordings::dash_date(day),
                            got.fetched,
                            human_size(got.bytes),
                            got.skipped,
                            if got.complete {
                                "complete".to_string()
                            } else {
                                format!("{} unfinished", got.problems.len())
                            }
                        );
                    }
                }
            });
        }
    });
}

/// Read every camera's clock; keep the readings beside the day's footage
/// and correct the times of a camera whose clock is off. True when the
/// cloud refused the login.
fn watch_clocks(
    session: &kagaz_core::cameras::tapo::Session,
    cams: &[kagaz_core::cameras::tapo::Camera],
    root: &std::path::Path,
    stamp: &dyn Fn() -> String,
) -> bool {
    let mut refused = false;
    use kagaz_core::cameras::tapo::clock;
    use kagaz_core::cameras::tapo::recordings::{self, Recordings};
    for cam in cams {
        let rec = Recordings::new(session, cam);
        let asked = unix_now();
        let answer = session.device_request(
            &cam.device_id,
            &cam.app_server,
            "getClockStatus",
            serde_json::json!({ "system": { "name": "clock_status" } }),
        );
        let at = (asked + unix_now()) / 2;
        let camera = match answer {
            Ok(v) => match v
                .pointer("/system/clock_status/seconds_from_1970")
                .and_then(serde_json::Value::as_i64)
            {
                Some(t) => t,
                None => continue,
            },
            Err(e) => {
                refused |= matches!(e, kagaz_core::cameras::tapo::CloudError::Unauthorized);
                println!("{} [{}] clock check failed: {e}", stamp(), cam.name);
                continue;
            }
        };
        let Ok(offset) = rec.utc_offset_minutes() else {
            continue;
        };
        let reading = clock::Reading { at, camera };
        let wrong = (at - camera).abs() > clock::WRONG_AFTER;
        if wrong {
            println!("{} [{}] clock is {} s off", stamp(), cam.name, at - camera);
        }
        // The camera files footage by its own day; a correction left open
        // may sit in the day before (the clock jumped past midnight).
        let day = recordings::day_of(camera, offset);
        let before = recordings::day_of(camera - 86_400, offset);
        for (d, main) in [(day.as_str(), true), (before.as_str(), false)] {
            let dashed = recordings::dash_date(d);
            let mut saved = clock::load_day(root, &cam.device_id, &dashed);
            let open = saved.corrections.iter().any(|c| c.open);
            if !main && !open {
                continue;
            }
            let clips = if wrong || open {
                rec.clips(d).unwrap_or_default()
            } else {
                Vec::new()
            };
            clock::record_reading(&mut saved, reading.clone(), &clips);
            if let Err(e) = clock::save_day(root, &cam.device_id, &dashed, &saved) {
                println!(
                    "{} [{}] could not save the clock record: {e}",
                    stamp(),
                    cam.name
                );
            }
        }
    }
    refused
}

/// The camera the user named: by device id, exact name, then part of the name.
fn find_camera<'a>(
    cams: &'a [kagaz_core::cameras::tapo::Camera],
    camera: &str,
) -> Result<&'a kagaz_core::cameras::tapo::Camera> {
    let needle = camera.to_lowercase();
    cams.iter()
        .find(|c| c.device_id.eq_ignore_ascii_case(camera) || c.name.to_lowercase() == needle)
        .or_else(|| {
            cams.iter()
                .find(|c| c.name.to_lowercase().contains(&needle))
        })
        .ok_or_else(|| {
            anyhow::anyhow!("no camera matches \"{camera}\"; `kagaz tapo cameras` lists them")
        })
}

fn intercom_command(cmd: IntercomCommand) -> Result<()> {
    use kagaz_core::intercom::{sip, SipAccount};
    match cmd {
        IntercomCommand::Setup {
            server,
            port,
            transport,
            user,
            name,
            from_file,
        } => {
            let text = std::fs::read_to_string(&from_file)
                .with_context(|| format!("cannot read {}", from_file.display()))?;
            let field = |key: &str| {
                text.lines()
                    .find_map(|l| l.trim().strip_prefix(&format!("{key}=")))
                    .map(|v| v.trim().to_string())
            };
            let username = field("username").unwrap_or(user);
            let password = field("password")
                .ok_or_else(|| anyhow::anyhow!("no `password=` line in {}", from_file.display()))?;
            let account = SipAccount {
                username,
                password,
                display_name: name,
                server,
                port,
                transport,
                expires: 1800,
            };
            account.save()?;
            println!(
                "Saved intercom account {} on {}:{} ({}). Test it with `kagaz intercom register`.",
                account.username, account.server, account.port, account.transport
            );
            Ok(())
        }
        IntercomCommand::Register { listen } => {
            let account = SipAccount::load()?;
            println!(
                "Registering {} to {}:{} over {}...",
                account.username, account.server, account.port, account.transport
            );
            let mut conn = sip::Connection::open(&account, std::time::Duration::from_secs(10))?;
            let reg = sip::register(&account, &mut conn)?;
            println!(
                "Registered. The server granted {} s; we are {}.",
                reg.expires, reg.local
            );
            if listen {
                println!("Listening for the doorbell's call (Ctrl+C to stop)...");
                loop {
                    match conn.recv() {
                        Ok(msg) => println!("<- {}", msg.start),
                        Err(e) => {
                            // A read timeout is normal between messages.
                            if e.to_string().contains("timed out")
                                || e.to_string().contains("would block")
                            {
                                continue;
                            }
                            return Err(e.into());
                        }
                    }
                }
            }
            Ok(())
        }
        IntercomCommand::Cloud {
            listen,
            answer,
            call,
            number,
            seconds,
            press,
            watch,
            sound,
            family,
            invite,
            last,
            email,
            mobile,
            country_code,
            remark,
            remove,
        } => {
            use kagaz_core::intercom::onetouch::Session;
            if let Some(name) = &watch {
                return watch_onetouch_live(name, seconds, sound);
            }
            if family || invite.is_some() || remove.is_some() {
                let mut session = Session::load()?
                    .ok_or_else(|| anyhow::anyhow!("not signed in to OneTouch; sign in from the Doorbell pane first"))?;
                let role = session.account()?.role;
                if let Some(name) = &invite {
                    let member = kagaz_core::intercom::onetouch::history::NewMember {
                        first_name: name.clone(),
                        last_name: last.clone().unwrap_or_default(),
                        email: email.clone().unwrap_or_default(),
                        phone_code: country_code.clone().unwrap_or_default(),
                        mobile: mobile.clone().unwrap_or_default(),
                        remark: remark.clone().unwrap_or_default(),
                    };
                    let r = session.invite(&role, &member)?;
                    println!(
                        "Invited {name}: {}{}",
                        if r.emailed { "OneTouch emailed them" } else { "OneTouch texted them" },
                        if r.message.is_empty() { String::new() } else { format!(" ({})", r.message) }
                    );
                }
                if let Some(id) = &remove {
                    session.remove_member(&role, id)?;
                    println!("Removed member {id}.");
                }
                let people = session.people(&role)?;
                println!("Family members: {}", people.len());
                for p in &people {
                    println!(
                        "  {}  id {}{}{}",
                        p.name,
                        if p.id.is_empty() { "-" } else { &p.id },
                        if p.email.is_empty() { String::new() } else { format!("  {}", p.email) },
                        if p.sip.is_empty() { String::new() } else { format!("  number {}", p.sip) }
                    );
                }
                return Ok(());
            }
            use kagaz_core::intercom::phone::{Event as PhoneEvent, MediaOut, Phone};
            use std::sync::atomic::{AtomicUsize, Ordering};
            use std::sync::Arc;
            // A live setup from the saved session; else the call line the
            // window kept from its last setup (it needs no live sign-in).
            let live = Session::load()
                .map_err(|e| e.to_string())
                .and_then(|s| s.ok_or_else(|| "not signed in to OneTouch".to_string()))
                .and_then(|s| s.call_setup().map_err(|e| e.to_string()));
            let setup = match live {
                Ok(setup) => setup,
                Err(why) => {
                    let path = kagaz_core::paths::config_dir().join("onetouch-line.json");
                    let saved: Option<serde_json::Value> = std::fs::read(&path)
                        .ok()
                        .and_then(|b| serde_json::from_slice(&b).ok());
                    let parsed = saved.and_then(|v| {
                        Some((
                            serde_json::from_value::<kagaz_core::intercom::SipAccount>(
                                v["line"].clone(),
                            )
                            .ok()?,
                            serde_json::from_value::<
                                Vec<kagaz_core::intercom::onetouch::calls::CallDevice>,
                            >(v["devices"].clone())
                            .unwrap_or_default(),
                        ))
                    });
                    let (line, devices) = parsed.ok_or_else(|| {
                        anyhow::anyhow!("{why}; sign in to OneTouch from the Doorbell pane first")
                    })?;
                    println!("({why}; using the call line saved by the window)");
                    kagaz_core::intercom::onetouch::calls::CallSetup {
                        line,
                        rtp_scrambled: false,
                        devices,
                    }
                }
            };
            println!("The account can call:");
            for d in &setup.devices {
                println!(
                    "  {} ({}, {}{})",
                    d.name,
                    d.kind,
                    if d.online { "online" } else { "offline" },
                    if d.door_dtmf.is_empty() { "" } else { ", opens a door" }
                );
            }
            if setup.rtp_scrambled {
                println!("Note: this account scrambles call media, which Kagaz cannot play yet.");
            }
            let target = match &call {
                Some(name) => {
                    let n = name.to_lowercase();
                    Some(
                        setup
                            .devices
                            .iter()
                            .find(|d| d.name.to_lowercase().contains(&n))
                            .ok_or_else(|| anyhow::anyhow!("no device called \"{name}\""))?
                            .clone(),
                    )
                }
                None => number.map(|n| {
                    let sip = if n == "self" { setup.line.username.clone() } else { n };
                    kagaz_core::intercom::onetouch::calls::CallDevice {
                        name: if sip == setup.line.username {
                            "the account's other phones".into()
                        } else {
                            "that number".into()
                        },
                        sip,
                        kind: "other".into(),
                        door_dtmf: String::new(),
                        online: true,
                    }
                }),
            };
            let names: Vec<(String, String)> = setup
                .devices
                .iter()
                .map(|d| (d.sip.clone(), d.name.clone()))
                .collect();
            let audio = Arc::new(AtomicUsize::new(0));
            let (video, keys) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
            let (a, v, k) = (audio.clone(), video.clone(), keys.clone());
            let (tx, rx) = std::sync::mpsc::channel();
            let phone = Phone::start(
                setup.line.clone(),
                move |e| {
                    let _ = tx.send(e);
                },
                move |m| match m {
                    MediaOut::Audio(pcm) => {
                        a.fetch_add(pcm.len(), Ordering::Relaxed);
                    }
                    MediaOut::Video(unit) => {
                        v.fetch_add(1, Ordering::Relaxed);
                        if unit.key {
                            k.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    MediaOut::VideoStats(_) | MediaOut::KeyframeWanted => {}
                },
            );
            let name_of = |number: &str| {
                names
                    .iter()
                    .find(|(n, _)| n == number)
                    .map(|(_, name)| name.clone())
                    .unwrap_or_else(|| "an unknown caller".into())
            };
            let mut connected_at: Option<std::time::Instant> = None;
            let mut called = false;
            loop {
                let e = match rx.recv_timeout(std::time::Duration::from_millis(500)) {
                    Ok(e) => Some(e),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => None,
                    Err(_) => break,
                };
                match e {
                    Some(PhoneEvent::Line { up: true, detail }) => {
                        println!("Line up ({detail}).");
                        if let Some(t) = &target {
                            if !called {
                                called = true;
                                println!("Calling {}...", t.name);
                                phone.call(&t.sip);
                            }
                        } else if !listen {
                            break;
                        } else {
                            println!("Waiting for rings (Ctrl+C to stop)...");
                        }
                    }
                    Some(PhoneEvent::Line { up: false, detail }) => {
                        println!("Line down: {detail}");
                        if !listen && target.is_none() {
                            anyhow::bail!("could not sign in: {detail}");
                        }
                    }
                    Some(PhoneEvent::Incoming { number, video, .. }) => {
                        println!(
                            "RING from {}{}",
                            name_of(&number),
                            if video { " (with video)" } else { "" }
                        );
                        if answer {
                            println!("Answering...");
                            phone.answer();
                        }
                    }
                    Some(PhoneEvent::Outgoing { .. }) => {}
                    Some(PhoneEvent::Others { contacts }) => {
                        println!("Other devices signed in on this line: {}", contacts.len());
                        for c in &contacts {
                            println!("  {c}");
                        }
                    }
                    Some(PhoneEvent::Ringing { .. }) => println!("It is ringing there."),
                    Some(PhoneEvent::MediaChanged { video, send_video, .. }) => println!(
                        "The call's media changed: their video {}, ours {}.",
                        if video { "on" } else { "off" },
                        if send_video { "wanted" } else { "not wanted" }
                    ),
                    Some(PhoneEvent::Connected { video, .. }) => {
                        println!(
                            "Connected{}; staying {seconds} s.",
                            if video { " with video" } else { "" }
                        );
                        connected_at = Some(std::time::Instant::now());
                        if let Some(key) = press {
                            println!("Pressing {key}.");
                            phone.dtmf(key);
                        }
                    }
                    Some(PhoneEvent::Ended { reason, .. }) => {
                        println!(
                            "Call ended: {reason}. Received {:.1} s of voice, {} pictures ({} keyframes).",
                            audio.swap(0, Ordering::Relaxed) as f64 / 8000.0,
                            video.swap(0, Ordering::Relaxed),
                            keys.swap(0, Ordering::Relaxed)
                        );
                        connected_at = None;
                        if target.is_some() {
                            break;
                        }
                    }
                    None => {}
                }
                if connected_at.is_some_and(|t| t.elapsed().as_secs() >= seconds) {
                    println!("Hanging up.");
                    phone.hangup();
                    connected_at = None;
                }
            }
            drop(phone);
            // Give the sign-out a moment to reach the server.
            std::thread::sleep(std::time::Duration::from_secs(2));
            println!("Signed out.");
            Ok(())
        }
        IntercomCommand::Listen { port } => {
            use kagaz_core::intercom::incoming::Listener;
            let listener = Listener::bind(port)?;
            println!("Listening for the doorbell on UDP {port} (Ctrl+C to stop)...");
            loop {
                let call = listener.next_call()?;
                let media = call.media();
                println!(
                    "RING from {} <{}> | video: {} | from {}",
                    call.caller(),
                    call.caller_uri(),
                    if media.has_video() { "yes" } else { "no" },
                    call.remote()
                );
                call.ringing()?;
                // We only alert for now; let the call ring until the caller gives up.
                if let Err(e) = call.wait_end() {
                    println!("call ended: {e}");
                } else {
                    println!("call ended");
                }
            }
        }
    }
}

fn xiaomi_command(cmd: XiaomiCommand) -> Result<()> {
    use kagaz_core::cameras::xiaomi::{Login, PhoneLogin, QrLogin, Session};
    use std::io::IsTerminal;
    let path = Session::default_path();
    let pending = Login::pending_path();
    let interactive = std::io::stdin().is_terminal();
    let old_device = Session::load(&path).ok().map(|s| s.device_id);
    match cmd {
        XiaomiCommand::Login { user, password_stdin, qr, phone } => {
            if qr {
                let mut qr = QrLogin::start(old_device.as_deref())?;
                println!(
                    "Scan this with a Xiaomi phone (Settings > Xiaomi Account) or any QR code scanner, such as a phone's camera \
                     or Google Lens: it opens Xiaomi's sign-in page on the phone, and signing in there signs in Kagaz.\n"
                );
                print_qr(&qr.login_url)?;
                let picture = kagaz_core::paths::cache_dir().join("xiaomi-qr.png");
                if let Ok(png) = qr.image() {
                    kagaz_core::cameras::xiaomi::account::write_private(&picture, &png)?;
                    println!("The same code as a picture: {}", picture.display());
                }
                if !qr.tips.is_empty() {
                    println!("Xiaomi says: {}", qr.tips);
                }
                println!("Or open this link on a phone signed in to Xiaomi (this may fail with error 70036):\n  {}\n", qr.login_url);
                println!("Waiting for the scan (Ctrl+C to stop)...");
                let session = qr.wait();
                let _ = std::fs::remove_file(&picture);
                return xiaomi_finish(session?, &path);
            }
            if phone {
                let number = match user {
                    Some(u) => u,
                    None => prompt("Phone number with its country code (such as +91 98765 43210): ")?,
                };
                let mut login = PhoneLogin::new(&number)?;
                let step = login.send();
                return xiaomi_drive(login, step, interactive, &path, &PhoneLogin::pending_path());
            }
            let user = match user {
                Some(u) => u,
                None => prompt("Xiaomi account (email, phone number with country code, or Xiaomi ID): ")?,
            };
            let password = if password_stdin {
                let mut s = String::new();
                std::io::stdin().read_line(&mut s)?;
                s.trim_end_matches(['\r', '\n']).to_string()
            } else {
                prompt_secret("Password (not shown): ")?
            };
            let mut login = Login::new(&user, &password, old_device.as_deref());
            let step = login.begin();
            xiaomi_drive(login, step, interactive, &path, &pending)
        }
        XiaomiCommand::Code { code } => {
            if let Some(mut login) = PhoneLogin::load(&PhoneLogin::pending_path()) {
                let step = login.code(&code);
                return xiaomi_drive(login, step, interactive, &path, &PhoneLogin::pending_path());
            }
            let mut login = Login::load(&pending).ok_or_else(xiaomi_nothing_pending)?;
            let step = login.code(&code);
            xiaomi_drive(login, step, interactive, &path, &pending)
        }
        XiaomiCommand::Captcha { text } => {
            if let Some(mut login) = PhoneLogin::load(&PhoneLogin::pending_path()) {
                let step = login.captcha(&text);
                return xiaomi_drive(login, step, interactive, &path, &PhoneLogin::pending_path());
            }
            let mut login = Login::load(&pending).ok_or_else(xiaomi_nothing_pending)?;
            let step = login.captcha(&text);
            xiaomi_drive(login, step, interactive, &path, &pending)
        }
        XiaomiCommand::Logout => {
            let _ = std::fs::remove_file(&pending);
            let _ = std::fs::remove_file(PhoneLogin::pending_path());
            match std::fs::remove_file(&path) {
                Ok(()) => println!("Forgot the Xiaomi sign-in at {}.", path.display()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => println!("No saved Xiaomi sign-in."),
                Err(e) => return Err(e.into()),
            }
            Ok(())
        }
        XiaomiCommand::Watch { camera, seconds, quality, output, from } => {
            use kagaz_core::cameras::xiaomi::live::{self, Quality};
            use kagaz_core::media::Media;
            let mut session = Session::load(&path)
                .map_err(|_| anyhow::anyhow!("not signed in; run `kagaz xiaomi login` first"))?;
            let mut cams = xiaomi_cameras(&mut session, &path)?;
            let known: Vec<std::net::Ipv4Addr> = cams.iter().filter_map(|c| c.ip.parse().ok()).collect();
            let here = kagaz_core::cameras::xiaomi::local::find(&known, std::time::Duration::from_secs(2));
            for c in &mut cams {
                if let Some(ip) = here.get(&c.did) {
                    c.ip = ip.to_string();
                }
            }
            let wanted = camera.to_lowercase();
            let cam = cams
                .iter()
                .find(|c| c.did == camera || c.name.to_lowercase().contains(&wanted))
                .ok_or_else(|| anyhow::anyhow!("no camera called {camera}"))?
                .clone();
            let quality = match quality.as_str() {
                "auto" => Quality::Auto,
                "low" => Quality::Low,
                _ => Quality::High,
            };
            let started = std::time::Instant::now();
            let mut view = match from {
                Some(t) => live::open_playback(&mut session, &cam, t, t + seconds as i64 + 60),
                None => live::open(&mut session, &cam, quality, true),
            }
            .map_err(|e| anyhow::anyhow!(e))?;
            let _ = session.save(&path);
            println!("Connected to {} over {} in {:.1} s.", cam.name, view.protocol(), started.elapsed().as_secs_f32());
            if from.is_some() {
                match view.answer(std::time::Duration::from_secs(6)) {
                    Some((cmd, text)) => println!("The camera answered {cmd:#x}: {}", text.chars().take(300).collect::<String>()),
                    None => println!("No answer to the playback request within 3 s."),
                }
            }
            let mp4 = output.as_ref().is_some_and(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp4")));
            let mut recorder = match &output {
                Some(p) if mp4 => Some(kagaz_core::mp4::Recorder::create(p)?),
                _ => None,
            };
            let mut file = match &output {
                Some(p) if !mp4 => Some(std::fs::File::create(p)?),
                _ => None,
            };
            let (mut pictures, mut keys, mut bytes, mut sound) = (0u32, 0u32, 0usize, 0usize);
            let mut first_key = None;
            let until = std::time::Instant::now() + std::time::Duration::from_secs(seconds);
            while std::time::Instant::now() < until {
                for m in view.next().map_err(|e| anyhow::anyhow!(e))? {
                    if let Some(r) = recorder.as_mut() {
                        r.push(&m)?;
                    }
                    match m {
                        Media::Video { data, key, .. } => {
                            pictures += 1;
                            bytes += data.len();
                            if key {
                                keys += 1;
                                first_key.get_or_insert(started.elapsed().as_secs_f32());
                            }
                            if let Some(f) = file.as_mut() {
                                std::io::Write::write_all(f, &data)?;
                            }
                        }
                        Media::Audio { pcm, .. } => sound += pcm.len(),
                        Media::Ended(_) => {}
                    }
                }
            }
            println!(
                "{pictures} pictures ({keys} key, first after {:.1} s), {} KB; {:.1} s of sound.",
                first_key.unwrap_or(0.0),
                bytes / 1000,
                sound as f32 / 8000.0
            );
            if let Some(r) = recorder {
                let saved = r.finish()?;
                println!("Saved {:.1} s, {} KB, to {}.", saved.seconds, saved.bytes / 1000, saved.path.display());
            }
            Ok(())
        }
        XiaomiCommand::Footage { camera, from, to, step } => {
            let mut session = Session::load(&path)
                .map_err(|_| anyhow::anyhow!("not signed in; run `kagaz xiaomi login` first"))?;
            let mut cams = xiaomi_cameras(&mut session, &path)?;
            let known: Vec<std::net::Ipv4Addr> = cams.iter().filter_map(|c| c.ip.parse().ok()).collect();
            let here = kagaz_core::cameras::xiaomi::local::find(&known, std::time::Duration::from_secs(2));
            for c in &mut cams {
                if let Some(ip) = here.get(&c.did) {
                    c.ip = ip.to_string();
                }
            }
            let cam = cams
                .iter()
                .find(|c| c.did == camera || c.name.to_lowercase().contains(&camera.to_lowercase()))
                .ok_or_else(|| anyhow::anyhow!("no camera called {camera}"))?
                .clone();
            let started = std::time::Instant::now();
            let mut asked = 0;
            let mut card = kagaz_core::cameras::xiaomi::card::Card::open(&mut session, &cam).map_err(|e| anyhow::anyhow!(e))?;
            let mut files = Vec::new();
            let mut t = from;
            while t < to {
                if let Some(file) = card.at(t).map_err(|e| anyhow::anyhow!(e))? {
                    if !files.contains(&file) {
                        files.push(file);
                    }
                }
                asked += 1;
                t += step.max(60);
            }
            println!("Asked {asked} times in {:.1} s; {} files:", started.elapsed().as_secs_f32(), files.len());
            for (start, length) in files {
                println!("  {start} +{length}s");
            }
            Ok(())
        }
        XiaomiCommand::Cameras { json } => {
            let mut session = Session::load(&path)
                .map_err(|_| anyhow::anyhow!("not signed in; run `kagaz xiaomi login` first"))?;
            let cams = xiaomi_cameras(&mut session, &path)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&cams)?);
            } else {
                xiaomi_print(&cams);
            }
            Ok(())
        }
    }
}

fn xiaomi_nothing_pending() -> anyhow::Error {
    anyhow::anyhow!("no Xiaomi sign-in is waiting (they last 15 minutes); run `kagaz xiaomi login` again")
}

/// The steps a Xiaomi sign-in can be continued with.
trait XiaomiSteps {
    fn captcha(&mut self, text: &str) -> Result<kagaz_core::cameras::xiaomi::Step, kagaz_core::cameras::xiaomi::XiaomiError>;
    fn code(&mut self, code: &str) -> Result<kagaz_core::cameras::xiaomi::Step, kagaz_core::cameras::xiaomi::XiaomiError>;
    fn save(&self, path: &std::path::Path) -> Result<(), kagaz_core::cameras::xiaomi::XiaomiError>;
}

macro_rules! xiaomi_steps {
    ($t:ty) => {
        impl XiaomiSteps for $t {
            fn captcha(&mut self, text: &str) -> Result<kagaz_core::cameras::xiaomi::Step, kagaz_core::cameras::xiaomi::XiaomiError> {
                <$t>::captcha(self, text)
            }
            fn code(&mut self, code: &str) -> Result<kagaz_core::cameras::xiaomi::Step, kagaz_core::cameras::xiaomi::XiaomiError> {
                <$t>::code(self, code)
            }
            fn save(&self, path: &std::path::Path) -> Result<(), kagaz_core::cameras::xiaomi::XiaomiError> {
                <$t>::save(self, path)
            }
        }
    };
}
xiaomi_steps!(kagaz_core::cameras::xiaomi::Login);
xiaomi_steps!(kagaz_core::cameras::xiaomi::PhoneLogin);

/// Take a sign-in through Xiaomi's steps: asked for here in a terminal, or
/// kept in a private file with the command that continues it.
fn xiaomi_drive(
    mut login: impl XiaomiSteps,
    mut step: Result<kagaz_core::cameras::xiaomi::Step, kagaz_core::cameras::xiaomi::XiaomiError>,
    interactive: bool,
    path: &std::path::Path,
    pending: &std::path::Path,
) -> Result<()> {
    use kagaz_core::cameras::xiaomi::{Step, XiaomiError};
    let log = kagaz_core::paths::cache_dir().join("xiaomi-login.log");
    // What was last asked, to ask again after a wrong answer.
    let mut asked: Option<bool> = None; // Some(true) = captcha, Some(false) = code
    loop {
        match step {
            Ok(Step::Done(session)) => {
                let _ = std::fs::remove_file(pending);
                let _ = std::fs::remove_file(kagaz_core::paths::cache_dir().join("xiaomi-captcha.png"));
                return xiaomi_finish(session, path);
            }
            Ok(Step::Captcha(picture)) => {
                let ext = if picture.starts_with(b"\x89PNG") { "png" } else { "jpg" };
                let file = kagaz_core::paths::cache_dir().join(format!("xiaomi-captcha.{ext}"));
                kagaz_core::cameras::xiaomi::account::write_private(&file, &picture)?;
                println!("Xiaomi wants the characters in this picture (capitals count): {}", file.display());
                asked = Some(true);
                if !interactive {
                    login.save(pending)?;
                    println!("Continue with: kagaz xiaomi captcha <characters>");
                    return Ok(());
                }
                let text = prompt("Characters: ")?;
                step = login.captcha(&text);
            }
            Ok(Step::Code { by_email, to }) => {
                let how = if by_email { "email" } else { "text message" };
                let to = if to.is_empty() { String::new() } else { format!(" to {to}") };
                println!("Xiaomi sent a code by {how}{to}.");
                asked = Some(false);
                login.save(pending)?;
                if !interactive {
                    println!("Continue with: kagaz xiaomi code <code>");
                    return Ok(());
                }
                let code = prompt("Code: ")?;
                step = login.code(&code);
            }
            Err(XiaomiError::WrongCode) if interactive && asked.is_some() => {
                println!("Xiaomi did not accept that; try again.");
                let again = prompt(if asked == Some(true) { "Characters: " } else { "Code: " })?;
                step = if asked == Some(true) { login.captcha(&again) } else { login.code(&again) };
            }
            Err(XiaomiError::Page { title, .. }) if title.contains("security information") => {
                let _ = std::fs::remove_file(pending);
                anyhow::bail!(
                    "Xiaomi accepted the sign-in but wants an email address added to the account before \
                     it lets a new device in, and only its own web page can do that. Either add an email at \
                     https://account.xiaomi.com (Security), then run `kagaz xiaomi login` again, or sign in \
                     with `kagaz xiaomi login --qr` (scan the code with the Mi Home app's scanner). The steps are in {}.",
                    log.display()
                );
            }
            Err(XiaomiError::Page { title, .. }) => {
                let _ = std::fs::remove_file(pending);
                anyhow::bail!(
                    "Xiaomi wants this sign-in finished on its own web page{}, which a terminal cannot show. \
                     Sign in with `kagaz xiaomi login --qr` instead (scan the code with the Mi Home app's scanner), \
                     or sign in once from the Kagaz window. The steps, without passwords or codes, are in {}.",
                    if title.is_empty() { String::new() } else { format!(" (\"{title}\")") },
                    log.display()
                );
            }
            Err(e) => {
                if matches!(e, XiaomiError::WrongCode) {
                    login.save(pending)?;
                }
                return Err(anyhow::anyhow!("{e}. The steps, without passwords or codes, are in {}.", log.display()));
            }
        }
    }
}

fn xiaomi_finish(mut session: kagaz_core::cameras::xiaomi::Session, path: &std::path::Path) -> Result<()> {
    session.save(path)?;
    println!("Signed in. The sign-in is kept in {} (readable only by you).", path.display());
    match xiaomi_cameras(&mut session, path) {
        Ok(cams) => xiaomi_print(&cams),
        Err(e) => println!("Could not list the cameras yet: {e}"),
    }
    Ok(())
}

/// The account's cameras; the regions they are in and a renewed token are kept.
fn xiaomi_cameras(
    session: &mut kagaz_core::cameras::xiaomi::Session,
    path: &std::path::Path,
) -> Result<Vec<kagaz_core::cameras::xiaomi::Camera>> {
    let before = (session.pass_token.clone(), session.regions.clone());
    let cloud = session.connect()?;
    let (cams, regions) = cloud.cameras(&session.regions)?;
    if !regions.is_empty() {
        session.regions = regions;
    }
    if (session.pass_token.clone(), session.regions.clone()) != before {
        session.save(path)?;
    }
    Ok(cams)
}

fn xiaomi_print(cams: &[kagaz_core::cameras::xiaomi::Camera]) {
    println!("{} camera{} on the account:", cams.len(), if cams.len() == 1 { "" } else { "s" });
    let known: Vec<std::net::Ipv4Addr> = cams.iter().filter_map(|c| c.ip.parse().ok()).collect();
    let here = kagaz_core::cameras::xiaomi::local::find(&known, std::time::Duration::from_secs(2));
    for c in cams {
        let state = if c.online { "" } else { ", offline" };
        let lan = match here.get(&c.did) {
            Some(ip) => format!("on this network at {ip}"),
            None => "not found on this network".into(),
        };
        println!("  {}  ({}, {}, region {}{state}; {lan})", c.name, c.model, c.did, c.region);
    }
}

/// A QR code drawn with half-block characters, readable by a phone camera
/// from most terminals.
fn print_qr(text: &str) -> Result<()> {
    let code = qrcode::QrCode::new(text.as_bytes())?;
    let w = code.width();
    let dark = |x: i64, y: i64| {
        x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < w
            && code[(x as usize, y as usize)] == qrcode::Color::Dark
    };
    // Black modules on a white background, with a quiet zone of two modules,
    // whatever the terminal's own colours.
    let q = 2i64;
    let mut y = -q;
    while y < w as i64 + q {
        let mut line = String::from("  \x1b[47;30m");
        for x in -q..w as i64 + q {
            line.push(match (dark(x, y), dark(x, y + 1)) {
                (true, true) => '\u{2588}',
                (true, false) => '\u{2580}',
                (false, true) => '\u{2584}',
                (false, false) => ' ',
            });
        }
        line += "\x1b[0m";
        println!("{line}");
        y += 2;
    }
    println!();
    Ok(())
}

fn load_tapo_session(path: &std::path::Path) -> Result<kagaz_core::cameras::tapo::Session> {
    kagaz_core::cameras::tapo::Session::load(path)
        .map_err(|_| anyhow::anyhow!("not logged in; run `kagaz tapo login` first"))
}

fn cameras_serve(port: u16) -> Result<()> {
    use kagaz_core::cameras::tapo::{Session, TsServer};
    use kagaz_core::extras::go2rtc;
    let session = load_tapo_session(&Session::default_path())?;
    let cameras = session.cameras()?;
    if cameras.is_empty() {
        anyhow::bail!("no cameras on the account");
    }
    let server = TsServer::start(session, cameras.clone(), 0)?;
    println!(
        "Serving {} camera{} on 127.0.0.1:{}",
        cameras.len(),
        if cameras.len() == 1 { "" } else { "s" },
        server.port
    );
    let binary = go2rtc::ensure(&mut |e| match e {
        go2rtc::Event::Downloading { bytes } => println!(
            "Downloading the video engine go2rtc {} ({})...",
            go2rtc::VERSION,
            human_size(bytes)
        ),
        go2rtc::Event::Verified => println!("  checksum matches"),
        go2rtc::Event::Ready(p) => println!("Video engine: {}", p.display()),
    })?;
    let local = kagaz_core::cameras::tapo::local_sources(&server, &cameras);
    if !local.local.is_empty() {
        println!(
            "{} camera(s) on this network, viewed directly",
            local.local.len()
        );
    }
    let engine = go2rtc::Engine::start(&binary, port, &local.streams)?;
    server.set_engine_port(engine.api_port);
    println!(
        "Video engine running; its page lists every camera: {}",
        engine.ui_url()
    );
    for c in &cameras {
        println!("  {:<16} {}", c.name, engine.mp4_url(&c.name));
    }
    println!("Press Ctrl-C to stop.");
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}

/// Pick one device by what the user typed, or explain why that failed.
/// The system queue to print through, if the user asked for one.
fn queue_choice(queue: Option<String>, driver: bool, printer: &Device) -> Result<Option<String>> {
    if queue.is_some() {
        return Ok(queue);
    }
    if !driver {
        return Ok(None);
    }
    let queues = kagaz_core::print::system::queues()?;
    match kagaz_core::print::system::queue_for(&queues, printer) {
        Some(q) => Ok(Some(q.name.clone())),
        None => anyhow::bail!(
            "no print queue on this computer matches {}; `kagaz queues` lists them, and --queue picks one",
            title(printer)
        ),
    }
}

fn say_scan_event(e: Event) {
    match e {
        Event::Starting { source, dpi } => {
            let where_ = match source {
                Source::Glass => "the glass",
                Source::Feeder => "the feeder",
                Source::FeederDuplex => "the feeder, both sides",
                Source::Auto => "the scanner",
            };
            println!("  from {where_} at {dpi} dpi...");
        }
        Event::FeederEmpty => println!("  the feeder is empty; using the glass instead"),
        Event::Page { number, bytes } => {
            println!("  page {number} received ({})", human_size(bytes as u64))
        }
        Event::Substituted { note } => println!("  note: {note}"),
    }
}

fn say_print_event(e: PrintEvent) {
    match e {
        PrintEvent::Planned { plan: p } => println!(
            "  {} at {} dpi, {}, {}{}",
            kagaz_core::ipp::status::media_name(&p.media),
            p.dpi,
            if p.gray { "black and white" } else { "colour" },
            p.sides.keyword(),
            if p.copies > 1 {
                format!(", {} copies", p.copies)
            } else {
                String::new()
            }
        ),
        PrintEvent::Rendering { page, of } => println!("  rendering page {page} of {of}..."),
        PrintEvent::Validated => println!("  the printer accepts the job settings"),
        PrintEvent::Sending { bytes } => println!("  sending {}...", human_size(bytes as u64)),
        PrintEvent::Submitted { job_id, state } => println!("  job {job_id} {state}"),
    }
}

fn select_device<'a>(devices: &'a [Device], selector: &str) -> Result<&'a Device> {
    match kagaz_core::find(devices, selector) {
        Ok(d) => Ok(d),
        Err(SelectError::Ambiguous { candidates, .. }) => {
            eprintln!("\"{selector}\" matches several devices:");
            for i in candidates {
                eprintln!("  {i}. {}", title(&devices[i - 1]));
            }
            anyhow::bail!("pick one by number")
        }
        Err(e) => {
            if devices.is_empty() {
                anyhow::bail!("{e}: nothing was found at all (see `kagaz discover`)");
            }
            eprintln!("Found:");
            for (i, d) in devices.iter().enumerate() {
                eprintln!("  {}. {}", i + 1, title(d));
            }
            anyhow::bail!("{e}")
        }
    }
}

fn title(d: &Device) -> String {
    if d.name.is_empty() {
        d.model.clone().unwrap_or_else(|| "Unknown device".into())
    } else {
        d.name.clone()
    }
}

fn verdict(driverless: bool, driver_only: bool, yes: &str, needs_driver: &str) -> String {
    if driverless {
        format!("yes, {yes}")
    } else if driver_only {
        format!("possible, {needs_driver}")
    } else {
        "not advertised".to_string()
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Live view of a OneTouch device by the window's own route: Kagaz speaks
/// RTSP to the relay itself and reports the pictures and sound that arrive.
fn watch_onetouch_live(name: &str, seconds: u64, sound: bool) -> anyhow::Result<()> {
    use kagaz_core::intercom::onetouch::{live::Live, Session};
    use kagaz_core::media::Media;
    let mut session = Session::load()
        .map_err(|e| anyhow::anyhow!("{e}"))?
        .ok_or_else(|| anyhow::anyhow!("not signed in to OneTouch; sign in from the Doorbell pane first"))?;
    let account = session.account().map_err(|e| anyhow::anyhow!("{e}"))?;
    let wanted = name.to_lowercase();
    let device = account
        .devices
        .iter()
        .find(|d| d.name.to_lowercase().contains(&wanted))
        .ok_or_else(|| {
            anyhow::anyhow!(
                "no device named like {name:?}; the account has: {}",
                account
                    .devices
                    .iter()
                    .map(|d| d.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })?;
    let target = session
        .live_target(&account, device)
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    println!(
        "Watching {} for {seconds} s (diary: {})",
        device.name,
        kagaz_core::paths::cache_dir().join("onetouch-live.log").display()
    );
    let (tx, rx) = std::sync::mpsc::channel();
    let live = Live::start(target, Box::new(move |m| tx.send(m).is_ok()));
    live.set_sound(sound);
    let start = std::time::Instant::now();
    let (mut pictures, mut keys, mut sound, mut first) = (0u64, 0u64, 0usize, false);
    while start.elapsed().as_secs() < seconds {
        match rx.recv_timeout(std::time::Duration::from_millis(200)) {
            Ok(Media::Video { data, key, .. }) => {
                pictures += 1;
                if key {
                    keys += 1;
                }
                if !first {
                    first = true;
                    println!(
                        "  first picture after {:.1} s ({} bytes{})",
                        start.elapsed().as_secs_f32(),
                        data.len(),
                        if key { ", a keyframe" } else { "" }
                    );
                }
            }
            Ok(Media::Audio { pcm, .. }) => sound += pcm.len(),
            Ok(Media::Ended(why)) => {
                println!(
                    "  ended: {}",
                    if why.is_empty() { "closed".to_string() } else { why }
                );
                break;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => break,
        }
    }
    println!(
        "{pictures} pictures ({keys} keyframes), {:.1} s of sound",
        sound as f64 / 8000.0
    );
    Ok(())
}
