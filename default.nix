# gagn -- floating desktop widgets written in Rust, GTK4 and GNU Guile Scheme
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
  pname = "gagn";
  version = "0.8.0";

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
  # link dependency, and the (gagn config) and (gagn theme) tests read the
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

    # cargoBuildHook builds under target/$CARGO_BUILD_TARGET on current
    # nixpkgs, but the target triple is not exported to installPhase.  Find the
    # release binary wherever cargo put it; a plain target/release build
    # matches the same pattern.
    install -Dm755 "$(find target -type f -path '*/release/gagn' -print -quit)" $out/bin/gagn
    install -d $out/share/guile/site/3.0
    cp -R scheme/gagn $out/share/guile/site/3.0/gagn
    install -Dm644 README.org $out/share/doc/gagn/README.org
    install -Dm644 NEWS.org $out/share/doc/gagn/NEWS.org
    install -Dm644 docs/gagn-banner.svg $out/share/doc/gagn/docs/gagn-banner.svg
    install -Dm644 docs/desktop.png $out/share/doc/gagn/docs/desktop.png
    install -Dm644 docs/demo.gif $out/share/doc/gagn/docs/demo.gif
    install -Dm644 docs/widgets.org $out/share/doc/gagn/widgets.org
    install -Dm644 LICENSE $out/share/licenses/gagn/LICENSE

    runHook postInstall
  '';

  meta = with lib; {
    description = "Floating desktop widget cards, a program in Rust, GTK4 and Guile Scheme";
    homepage = "https://github.com/jjba23/gagn";
    license = licenses.mit;
    platforms = platforms.linux;
  };
})
