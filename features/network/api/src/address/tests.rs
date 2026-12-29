use std::path::Path;

use super::*;

fn share(text: &str) -> Share {
    read(text).unwrap().share
}

#[test]
fn an_address_names_a_share_and_the_folder_inside_it() {
    let address = read(" smb://nas/media/Films/Old ones/ ").unwrap();
    assert_eq!(address.share, Share::new("nas", None, "media", None));
    assert_eq!(address.inside, Path::new("Films/Old ones"));
    assert_eq!(read("smb://nas/media").unwrap().inside, Path::new(""));
    assert_eq!(read("smb://nas//media//").unwrap().inside, Path::new(""));
}

#[test]
fn servers_and_shares_have_no_case_but_folders_do() {
    let address = read("SMB://NAS/Media/Films").unwrap();
    assert_eq!(address.share, share("smb://nas/media"));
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
    for server in ["smb://nas", "smb://NAS/", "smb://me@nas//"] {
        assert_eq!(
            read(server),
            Err(NotAnAddress::NoShare {
                server: "nas".to_owned()
            }),
            "{server}"
        );
    }
    for broken in [
        "smb://",
        "smb:///media",
        "smb://nas:port/media",
        "smb://my nas/media",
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
    let address = read("smb://nas/My%20Share/100%/caf%C3%A9").unwrap();
    assert_eq!(address.share.name, "my share");
    assert_eq!(address.inside, Path::new("100%/café"));
}

#[test]
fn a_share_s_address_reads_back_as_it() {
    for share in [
        Share::new("nas", None, "media", None),
        Share::new("192.168.1.20", Some(4455), "my share", Some("WORK;me")),
        Share::new("fe80::1", Some(445), "100%", Some("a@b:c/d")),
        Share::new("nas", None, "a\nb", None),
    ] {
        let address = share.address();
        assert!(!address.contains('\n'), "{address}");
        assert_eq!(read(&address).unwrap().share, share, "{address}");
    }
}

#[test]
fn a_password_in_an_address_is_left_out() {
    let share = share("smb://me:hunter2@nas/media");
    assert_eq!(share.user.as_deref(), Some("me"));
    assert!(!share.address().contains("hunter2"));
}
