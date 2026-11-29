# bibelot -- floating desktop widgets written in Rust, GTK4 and GNU Guile Scheme
#
# SPDX-License-Identifier: MIT

{
  lib,
  rustPlatform,
  pkg-config,
  gtk4,
  gtk4-layer-shell,
  guile,
  wayland,
}:

rustPlatform.buildRustPackage (finalAttrs: {
  pname = "bibelot";
  version = "0.4.0";

  src = lib.cleanSourceWith {
    src = ./.;
    filter =
      path: type:
      let
        base = baseNameOf (toString path);
      in
      !(builtins.elem (toString path) [ (toString ./target) ])
      && !(builtins.elem base [ "result" "dist" ".direnv" ])
      && lib.cleanSourceFilter path type;
  };

  cargoLock.lockFile = ./Cargo.lock;

  nativeBuildInputs = [ pkg-config ];
  buildInputs = [
    gtk4
    gtk4-layer-shell
    guile
    wayland
  ];

  doCheck = true;

  # The card tests do not map a window, so they need no compositor; Guile is a
  # link dependency, and the (bibelot config) and (bibelot theme) tests read the
  # modules from this checkout.
  checkPhase = ''
    runHook preCheck

    export HOME=$TMPDIR
    export XDG_RUNTIME_DIR=$TMPDIR

    cargo test --locked

    runHook postCheck
  '';

  installPhase = ''
    runHook preInstall

    install -Dm755 target/release/bibelot $out/bin/bibelot
    install -d $out/share/guile/site/3.0
    cp -R scheme/bibelot $out/share/guile/site/3.0/bibelot
    install -Dm644 README.org $out/share/doc/bibelot/README.org
    install -Dm644 NEWS.org $out/share/doc/bibelot/NEWS.org
    install -Dm644 docs/widgets.org $out/share/doc/bibelot/widgets.org
    install -Dm644 LICENSE $out/share/licenses/bibelot/LICENSE

    runHook postInstall
  '';

  meta = with lib; {
    description = "Floating desktop widget cards, a program in Rust, GTK4 and Guile Scheme";
    homepage = "https://github.com/jjba23/bibelot";
    license = licenses.mit;
    platforms = platforms.linux;
  };
})
