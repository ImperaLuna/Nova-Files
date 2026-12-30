use std::path::Path;

use super::*;

fn share(text: &str) -> Share {
    match read(text).unwrap().to {
        Target::Share(share) => share,
        Target::Server(server) => panic!("{server:?} is no share"),
    }
}

#[test]
fn an_address_names_a_share_and_the_folder_inside_it() {
    let address = read(" smb://nas/media/Films/Old ones/ ").unwrap();
    assert_eq!(
        address.to,
        Target::Share(Share::new("nas", None, "media", None))
    );
    assert_eq!(address.inside, Path::new("Films/Old ones"));
    assert_eq!(read("smb://nas/media").unwrap().inside, Path::new(""));
    assert_eq!(read("smb://nas//media//").unwrap().inside, Path::new(""));
}

#[test]
fn servers_and_shares_have_no_case_but_folders_do() {
    let address = read("SMB://NAS/Media/Films").unwrap();
    assert_eq!(address.to, read("smb://nas/media").unwrap().to);
    assert_eq!(address.inside, Path::new("Films"));
}

#[test]
fn a_user_and_a_port_are_read_too() {
    let named = share("smb://WORK;me@nas:4455/media");
    assert_eq!(named.user.as_deref(), Some("WORK;me"));
    assert_eq!(named.port, Some(4455));
    assert!(named.same_folder(&share("smb://nas:4455/media")));
    assert!(!named.same_folder(&share("smb://nas/media")));
    assert_eq!(share("smb://@nas/media").user, None);
    assert_eq!(share("smb://[fe80::1]:445/media").server, "fe80::1");
}

#[test]
fn text_that_is_no_address_says_why() {
    for other in ["", "nas", "/etc", "~/smb", "http://nas/media", "smb:/nas"] {
        assert_eq!(read(other), Err(NotAnAddress::OtherText), "{other}");
    }
    for broken in [
        "smb://",
        "smb:///media",
        "smb://nas:port/media",
        "smb://my nas/media",
        "sftp://-oProxyCommand=x/",
        "sftp://me@-pi",
        "smb://nas/media/../../etc",
        "smb://nas/media/%2e%2e/etc",
        "smb://nas/media/a%2Fb",
        "smb://nas/media/a%00b",
    ] {
        assert_eq!(read(broken), Err(NotAnAddress::Unreadable), "{broken}");
    }
    let long = format!("smb://nas/media/{}", "a".repeat(MAX_ADDRESS));
    assert_eq!(read(&long), Err(NotAnAddress::Unreadable));
}

#[test]
fn escapes_are_read_and_a_lone_percent_is_itself() {
    let text = "smb://nas/My%20Share/100%/caf%C3%A9";
    let address = read(text).unwrap();
    assert_eq!(share(text).name, "my share");
    assert_eq!(address.inside, Path::new("100%/café"));
}

#[test]
fn a_share_s_address_reads_back_as_it() {
    for share in [
        Share::new("nas", None, "media", None),
        Share::new("192.168.1.20", Some(4455), "my share", Some("WORK;me")),
        Share::new("fe80::1", Some(4450), "100%", Some("a@b:c/d")),
        Share::new("nas", None, "a\nb", None),
    ] {
        let address = share.address();
        assert!(!address.contains('\n'), "{address}");
        assert_eq!(self::share(&address), share, "{address}");
    }
}

#[test]
fn a_password_in_an_address_is_left_out() {
    let share = share("smb://me:hunter2@nas/media");
    assert_eq!(share.user.as_deref(), Some("me"));
    assert!(!share.address().contains("hunter2"));
}

#[test]
fn an_address_without_a_share_names_the_server() {
    let server = |port, user| Server::new(Scheme::Smb, "nas", port, user);
    for (text, named) in [
        ("smb://NAS/", server(None, None)),
        ("smb://nas:4455", server(Some(4455), None)),
        ("smb://me@nas", server(None, Some("me"))),
    ] {
        let address = read(text).unwrap();
        assert_eq!(address.to, Target::Server(named.clone()), "{text}");
        assert_eq!(read(&named.address()), Ok(address), "{text}");
        assert_eq!(named.share("Media").on(), named);
    }
}

#[test]
fn an_sftp_address_names_all_of_a_server_s_files_and_a_folder_in_them() {
    let pi = |port, user| Server::new(Scheme::Sftp, "MyPi", port, user).share("");
    for (text, named, inside) in [
        ("sftp://MyPi", pi(None, None), ""),
        ("SFTP://MyPi:22/", pi(None, None), ""),
        ("sftp://me@MyPi:2222", pi(Some(2222), Some("me")), ""),
        ("sftp://me:pw@MyPi/srv/a b", pi(None, Some("me")), "srv/a b"),
    ] {
        let address = read(text).unwrap();
        assert_eq!(address.to, Target::Share(named.clone()), "{text}");
        assert_eq!(address.inside, Path::new(inside), "{text}");
        assert_eq!(share(&named.address()), named, "{text}");
        assert_eq!(named.label(), "MyPi");
    }
}

#[test]
fn an_sftp_server_is_another_folder_for_each_user_and_never_an_smb_one() {
    let (mine, any) = (share("sftp://me@pi"), share("sftp://pi"));
    assert!(mine.same_server(&any) && !mine.same_folder(&any));
    assert!(!any.on().same_server(&share("smb://pi/x").on()));
}
