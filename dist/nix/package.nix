{
  lib,
  rustPlatform,
  pkg-config,
  wrapGAppsHook4,
  gtk4,
  gtk4-layer-shell,
  coreutils,
  cargo-about,
  versionCheckHook,
  # false: clipargo, everything (Nix has no optional dependencies, so the CLI is included);
  # true: clipargo-cli, only clipargo-copy and clipargo-paste, which link nothing but glibc
  cliOnly ? false,
}:

let
  pname = if cliOnly then "clipargo-cli" else "clipargo";
  packages = [
    "clipargo-copy"
    "clipargo-paste"
  ]
  ++ lib.optionals (!cliOnly) [
    "clipargod"
    "clipargo-default-gui"
  ];
  cargoPackageFlags = lib.concatMap (p: [
    "-p"
    p
  ]) packages;
in
rustPlatform.buildRustPackage {
  inherit pname;
  version = (lib.importTOML ../../Cargo.toml).workspace.package.version;

  src = lib.fileset.toSource {
    root = ../..;
    fileset = lib.fileset.unions [
      ../../Cargo.toml
      ../../Cargo.lock
      ../../crates
      ../../dist/systemd
      ../../LICENSE-MIT
      ../../LICENSE-APACHE
      ../../about.toml
      ../../about.hbs
    ];
  };
  cargoLock.lockFile = ../../Cargo.lock;

  cargoBuildFlags = cargoPackageFlags;
  # clipargo runs every test, clipargo-cli only its own crates' (no GTK in its inputs)
  cargoTestFlags =
    if cliOnly then
      cargoPackageFlags
      ++ [
        "-p"
        "clipargo-core"
      ]
    else
      [ "--workspace" ];

  nativeBuildInputs = lib.optionals (!cliOnly) [
    pkg-config
    wrapGAppsHook4
    cargo-about
  ];
  buildInputs = lib.optionals (!cliOnly) [
    gtk4
    gtk4-layer-shell
  ];

  # the hook would put a shell wrapper in front of every binary; only the popup needs GTK's environment
  dontWrapGApps = true;
  postFixup = lib.optionalString (!cliOnly) ''
    wrapGApp $out/bin/clipargo-default-gui
  '';

  # THIRD-PARTY-LICENSES.txt as the release workflow makes it (its IJG acknowledgement ships with
  # clipargod); systemd finds the bare ExecStart and kill in /usr/bin, which NixOS doesn't have
  postInstall = ''
    install -Dm644 -t $out/share/licenses/${pname} LICENSE-MIT LICENSE-APACHE
  ''
  + lib.optionalString (!cliOnly) ''
    cargo about generate --workspace --frozen about.hbs -o $out/share/licenses/${pname}/THIRD-PARTY-LICENSES.txt
    install -Dm644 -t $out/lib/systemd/user dist/systemd/clipargod.service
    substituteInPlace $out/lib/systemd/user/clipargod.service \
      --replace-fail "ExecStart=clipargod" "ExecStart=$out/bin/clipargod" \
      --replace-fail "ExecReload=kill" "ExecReload=${coreutils}/bin/kill"
  '';

  doInstallCheck = true;
  nativeInstallCheckInputs = [ versionCheckHook ];

  meta = {
    description = "Fast, lightweight clipboard manager for Wayland";
    homepage = "https://github.com/genogenov/clipargo";
    # clipargod's thumbnails use jpeg-encoder: (MIT OR Apache-2.0) AND IJG
    license =
      with lib.licenses;
      [
        mit
        asl20
      ]
      ++ lib.optional (!cliOnly) ijg;
    mainProgram = if cliOnly then "clipargo-paste" else "clipargod";
    platforms = lib.platforms.linux;
  };
}
