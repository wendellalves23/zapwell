{
  description = "Fast native WhatsApp client";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    # rust-toolchain.toml pins the compiler so local builds and CI agree.
    # This reads that file rather than restating the version here.
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      self,
      nixpkgs,
      rust-overlay,
      ...
    }:
    let
      systems = [
        "aarch64-linux"
        "x86_64-linux"
        # Nixpkgs unstable no longer supports x86_64-darwin.
        "aarch64-darwin"
      ];
      forAllSystems =
        f:
        nixpkgs.lib.genAttrs systems (
          system:
          f (
            import nixpkgs {
              inherit system;
              overlays = [ (import rust-overlay) ];
            }
          )
        );
    in
    {
      devShells = forAllSystems (
        pkgs:
        let
          inherit (pkgs.stdenv.hostPlatform) isLinux;
        in
        {
          default = pkgs.mkShell (
            {
              packages =
                with pkgs;
                [
                  (rust-bin.fromRustupToolchainFile ./rust-toolchain.toml)
                  rust-analyzer
                  pkg-config
                  cmake
                  perl
                  # The PipeWire output's and whisper.cpp's bindings are made
                  # by bindgen, which needs libclang on every platform.
                  rustPlatform.bindgenHook
                ]
                # On macOS the app links the system frameworks instead.
                ++ lib.optionals isLinux [
                  alsa-lib
                  pipewire
                  # dbus-1 for scap's screen-sharing bindings.
                  dbus
                  libxkbcommon
                  wayland
                  libGL
                  libx11
                  libxcursor
                  libxi
                  libxrandr
                ];
              ZAPWELL_TEST_RTL_FONT = "${pkgs.dejavu_fonts}/share/fonts/truetype/DejaVuSans.ttf";
            }
            // pkgs.lib.optionalAttrs isLinux {
              # The GUI dlopens its Wayland, X11 and GL libraries at run time.
              LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath (
                with pkgs;
                [
                  libxkbcommon
                  wayland
                  libGL
                  libx11
                  libxcursor
                  libxi
                  libxrandr
                ]
              );
            }
          );
        }
      );

      packages = forAllSystems (
        pkgs:
        let
          inherit (pkgs.stdenv.hostPlatform) isLinux isDarwin;
          toolchain = pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
          rustPlatform = pkgs.makeRustPlatform {
            cargo = toolchain;
            rustc = toolchain;
          };
          whisperModel = pkgs.fetchurl {
            url = "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-base-q5_1.bin";
            sha256 = "422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898";
          };
          runtimeLibs = with pkgs; [
            libxkbcommon
            wayland
            libGL
            libx11
            libxcursor
            libxi
            libxrandr
          ];
          zapwell = rustPlatform.buildRustPackage rec {
            pname = "zapwell";
            version = (pkgs.lib.importTOML ./Cargo.toml).package.version;
            src = self;

            # Import registry dependencies directly from Cargo.lock so ordinary
            # lock-file updates do not require refreshing a vendor hash. Git
            # dependencies remain pinned to their exact locked revisions.
            cargoLock = {
              lockFile = ./Cargo.lock;
              allowBuiltinFetchGit = true;
            };

            nativeBuildInputs =
              with pkgs;
              [
                pkg-config
                cmake
                perl
                makeWrapper
                # bindgen, for the PipeWire output's and whisper.cpp's
                # bindings, needs libclang.
                rustPlatform.bindgenHook
              ]
              ++ lib.optionals isLinux [
                removeReferencesTo
              ]
              # Sandboxed stand-ins for iconutil and codesign in bundle.sh.
              ++ lib.optionals isDarwin [
                icnsify
                rcodesign
              ];
            # On macOS the app links the system frameworks instead.
            buildInputs = pkgs.lib.optionals isLinux (
              with pkgs;
              [
                alsa-lib
                pipewire
                # dbus-1 for scap's screen-sharing bindings.
                dbus
                libGL
                libx11
              ]
            );
            # reqwest 0.13's verifier loads the system's CA certificates when a
            # client is built, and the build sandbox has none, so the updater's
            # test needs cacert's (its setup hook sets SSL_CERT_FILE).
            nativeCheckInputs = [ pkgs.cacert ];
            ZAPWELL_TEST_RTL_FONT = "${pkgs.dejavu_fonts}/share/fonts/truetype/DejaVuSans.ttf";

            # Newer nixpkgs' cargoSetupHook (NixOS/nixpkgs#537108) sets
            # OPENSSL_NO_VENDOR and LIBSQLITE3_SYS_USE_PKG_CONFIG, which would
            # make rusqlite look for a system SQLCipher and OpenSSL instead of
            # building its bundled SQLCipher with vendored OpenSSL.
            dontCargoUseSystemLibs = true;

            # The vendored OpenSSL (through rusqlite's bundled SQLCipher) embeds
            # its build line, compiler path included, in the binary. The app
            # never runs it, but the text alone would keep the whole compiler
            # (about 280 MiB) in the runtime closure. Fail the build if a
            # reference survives.
            disallowedReferences = pkgs.lib.optionals isLinux [ pkgs.stdenv.cc ];

            postFixup =
              # The GUI dlopens its Wayland, X11 and GL libraries at run time.
              pkgs.lib.optionalString isLinux ''
                find $out/bin -type f -exec remove-references-to -t ${pkgs.stdenv.cc} {} +
                wrapProgram $out/bin/zapwell \
                  --prefix LD_LIBRARY_PATH : ${pkgs.lib.makeLibraryPath runtimeLibs}
              ''
              # Sign after the strip hook, which would invalidate the signature.
              # The entitlement allows microphone access for voice messages.
              + pkgs.lib.optionalString isDarwin ''
                rcodesign sign \
                  --entitlements-xml-file packaging/macos/entitlements.plist \
                  $out/Applications/ZapWell.app
              '';

            postInstall =
              pkgs.lib.optionalString isLinux ''
                install -Dm644 packaging/applications/zapwell.desktop \
                  $out/share/applications/zapwell.desktop
                install -Dm644 packaging/icons/zapwell.svg \
                  $out/share/icons/hicolor/scalable/apps/zapwell.svg
                install -Dm644 contrib/omarchy/zapwell.json.tpl \
                  $out/share/zapwell/omarchy/zapwell.json.tpl
                install -Dm755 contrib/omarchy/zapwell-theme \
                  $out/share/zapwell/omarchy/zapwell-theme
                install -Dm644 ${whisperModel} \
                  $out/share/zapwell/models/ggml-base-q5_1.bin
              ''
              # Mirrors packaging/macos/bundle.sh: ZapWell.app around the built
              # binary, with the version stripped of any prerelease suffix.
              + pkgs.lib.optionalString isDarwin ''
                app=$out/Applications/ZapWell.app
                mkdir -p $app/Contents/MacOS $app/Contents/Resources
                mv $out/bin/zapwell $app/Contents/MacOS/zapwell
                chmod 755 $app/Contents/MacOS/zapwell
                # The command runs the bundled executable, so macOS applies the
                # bundle's Info.plist and entitlements, and start at login
                # records the bundled path.
                makeWrapper $app/Contents/MacOS/zapwell $out/bin/zapwell
                sed "s/__VERSION__/''${version%%-*}/g" packaging/macos/Info.plist \
                  > $app/Contents/Info.plist
                icnsify packaging/macos/icon-1024.png \
                  --output $app/Contents/Resources/zapwell.icns
                mkdir -p $app/Contents/Resources/models
                cp ${whisperModel} $app/Contents/Resources/models/ggml-base-q5_1.bin
              '';

            meta = {
              description = "Fast native WhatsApp client";
              homepage = "https://zapwell.systo.com.br";
              license = with pkgs.lib.licenses; [ mit gpl2Only ];
              mainProgram = "zapwell";
              # The flake publishes only aarch64-darwin. Older nixpkgs, for
              # example through follows, still list x86_64-darwin.
              platforms = pkgs.lib.platforms.linux ++ [ "aarch64-darwin" ];
            };
          };
        in
        {
          default = zapwell;
          inherit zapwell;
        }
      );

      homeManagerModules = {
        default = self.homeManagerModules.zapwell;
        zapwell = import ./nix/home-manager.nix self;
      };

      formatter = forAllSystems (pkgs: pkgs.nixfmt-tree);
    };
}
