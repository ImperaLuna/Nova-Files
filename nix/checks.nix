# Every check `nix flake check` runs, which is exactly what CI runs.
#
# Cargo checks build with the `ci` profile and reuse its dependency build
# from nix/build.nix. The checks in
# tools/ run as plain scripts over the source tree, with only the tools
# each one needs.
{
  pkgs,
  build,
}:
let
  inherit (build) craneLib ciArgs ciArtifacts;
  inherit (pkgs) lib;

  repoFiles = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ../Cargo.toml
      ../Cargo.lock
      ../clippy.toml
      ../app
      ../framework
      ../fronts
      ../helpers
      (lib.fileset.maybeMissing ../features)
      ../tools
      ../flake.nix
      ../nix
    ];
  };

  # A check that runs one tools/ script from the repo root.
  toolCheck =
    name: script: inputs:
    pkgs.runCommand "nova-files-${name}"
      {
        nativeBuildInputs = inputs;
      }
      ''
        cp -r ${repoFiles} source
        chmod -R u+w source
        cd source
        export HOME=$TMPDIR
        patchShebangs tools
        ${script}
        touch $out
      '';

in
{
  package = build.ciPackage;

  clippy = craneLib.cargoClippy (
    ciArgs
    // {
      cargoArtifacts = ciArtifacts;
      # --deny warnings: compiler warnings fail CI too.
      cargoClippyExtraArgs = "--workspace --all-targets -- --deny warnings";
    }
  );

  fmt = craneLib.cargoFmt { inherit (ciArgs) src pname version; };

  tests = craneLib.cargoNextest (
    ciArgs
    // {
      cargoArtifacts = ciArtifacts;
      cargoNextestExtraArgs = "--workspace --no-tests=warn --test-threads=$NIX_BUILD_CORES";
      # The D-Bus tests start a private dbus-daemon; the archive tests open
      # 7z archives through 7-Zip; the git tests read repositories with git.
      nativeCheckInputs = [
        pkgs.dbus
        pkgs._7zz
        pkgs.git
      ];
      # nextest runs this before the tests; the sources hold no scripts.
      postPatch = "install -D ${../tools/test-desktop.sh} tools/test-desktop.sh";
    }
  );

  # Advisories have a weekly workflow of their own.
  deny = craneLib.cargoDeny (
    ciArgs
    // {
      cargoDenyChecks = "bans licenses sources";
      cargoDenyExtraArgs = "--offline";
    }
  );

  machete = toolCheck "machete" "cargo-machete" [ pkgs.cargo-machete ];

  deps = toolCheck "deps" "tools/check-deps.sh" [
    pkgs.cargo
    pkgs.jq
  ];

  framework-size = toolCheck "framework-size" "tools/check-framework-size.sh" [ ];

  shared-part = toolCheck "shared-part" "tools/check-shared-part.sh --self-test" [ ];

  fork-links = toolCheck "fork-links" "tools/check-fork-links.sh" [ ];

  clippy-config = toolCheck "clippy-config" "tools/check-clippy-config.sh" [ ];

  file-length = toolCheck "file-length" "tools/check-file-length.sh" [ ];

  bare-numbers = toolCheck "bare-numbers" "tools/check-bare-numbers.sh" [
    pkgs.ast-grep
  ];

  comments = toolCheck "comments" "tools/check-comments.sh" [ pkgs.ast-grep ];

  test-code = toolCheck "test-code" "tools/check-test-code.sh" [ pkgs.ast-grep ];

  nix-fmt = toolCheck "nix-fmt" "nixfmt --check flake.nix nix/*.nix" [ pkgs.nixfmt ];

  # The installed desktop entry follows the freedesktop spec.
  desktop-entry =
    pkgs.runCommand "nova-files-desktop-entry"
      {
        nativeBuildInputs = [ pkgs.desktop-file-utils ];
      }
      ''
        desktop-file-validate ${build.ciPackage}/share/applications/*.desktop
        touch $out
      '';

  # `just install` and the Nix package lay out the same files, since both
  # run data/install.sh; each mode installs what it should.
  install-layout = pkgs.runCommand "nova-files-install-layout" { } ''
    mkdir programs
    touch programs/nova-files programs/nova-files-thumbnailer programs/nova-files-archiver \
      programs/nova-files-player
    for mode in launcher basic full; do
      bash ${../data}/install.sh --mode $mode --prefix $PWD/$mode --from programs \
        --app-id ${build.appId} --portal-bus-name ${build.portalBusName}
    done
    # The installed files, without the wrapper's hidden program.
    list() { (cd "$1" && find bin share -not -name '.*' \( -type f -o -type l \) | sort); }
    diff <(list ${build.ciPackage}) <(list basic)
    diff <(list basic) <(list full)
    diff <(list launcher) - <<EOF
    bin/nova-files
    bin/nova-files-archiver
    bin/nova-files-player
    bin/nova-files-thumbnailer
    share/dbus-1/services/${build.appId}.service
    EOF
    # A smaller mode over a bigger one leaves only its own files.
    bash ${../data}/install.sh --mode launcher --prefix $PWD/basic --from programs \
      --app-id ${build.appId} --portal-bus-name ${build.portalBusName}
    diff <(list launcher) <(list basic)
    bash ${../data}/install.sh --uninstall --prefix $PWD/full \
      --app-id ${build.appId} --portal-bus-name ${build.portalBusName}
    test -z "$(find full -type f)"
    touch $out
  '';

  duplicates = toolCheck "duplicates" "tools/check-duplicates.sh" [ pkgs.pmd ];

  # The NixOS module in each of its modes.
  module = import ./module-check.nix { inherit pkgs build; };
}
