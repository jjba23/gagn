;; gagn -- floating desktop widgets written in Rust, GTK4 and GNU Guile Scheme
;;
;; SPDX-License-Identifier: MIT

(use-modules (guix packages)
             (guix gexp)
             (guix git-download)
             (guix import crate)
             (guix build-system cargo)
             ((guix licenses)
              #:prefix license:)
             (gnu packages freedesktop)
             (gnu packages glib)
             (gnu packages gtk)
             (gnu packages guile)
             (gnu packages pkg-config))

(define %source-dir
  (dirname (current-filename)))

(define-public gagn
  (package
    (name "gagn")
    (version "0.7.1")
    (source
     (local-file %source-dir
                 #:recursive? #t
                 #:select? (git-predicate %source-dir)))
    (build-system cargo-build-system)
    (arguments
     '(#:cargo-package-crates '()
       #:install-source? #f
       #:tests? #t
       #:phases
       (modify-phases %standard-phases
         (replace 'check
           (lambda* (#:key tests? #:allow-other-keys)
             (when tests?
               (setenv "HOME" (getcwd))
               (setenv "XDG_RUNTIME_DIR" (getcwd))
               (invoke "cargo" "test" "--locked"))))
         (replace 'install
           (lambda* (#:key outputs #:allow-other-keys)
             (let ((out (assoc-ref outputs "out")))
               (install-file "target/release/gagn"
                             (string-append out "/bin"))
               ;; The program reads both modules at run time: the settings
               ;; language it evaluates for the cards, and the theme it draws
               ;; them with.
               (install-file "scheme/gagn/config.scm"
                             (string-append out
                                            "/share/guile/site/3.0/gagn"))
               (install-file "scheme/gagn/theme.scm"
                             (string-append out
                                            "/share/guile/site/3.0/gagn"))
               (install-file "README.org"
                             (string-append out "/share/doc/gagn"))
               (install-file "NEWS.org"
                             (string-append out "/share/doc/gagn"))
               (install-file "docs/gagn-banner.svg"
                             (string-append out "/share/doc/gagn/docs"))
               (install-file "docs/desktop.png"
                             (string-append out "/share/doc/gagn/docs"))
               (install-file "docs/demo.gif"
                             (string-append out "/share/doc/gagn/docs"))
               (install-file "docs/widgets.org"
                             (string-append out "/share/doc/gagn"))
               (install-file "LICENSE"
                             (string-append out "/share/licenses/gagn"))))))))
    (native-inputs (list guile-3.0 pkg-config))
    (inputs
     (append
      (cargo-inputs-from-lockfile "Cargo.lock")
      (list gtk gtk4-layer-shell guile-3.0 wayland)))
    (home-page "https://github.com/jjba23/gagn")
    (synopsis "Floating desktop widget cards")
    (description
     "Gagn owns the desktop widget catalogue, its readings, placement and
state file, the Gtk4 card surfaces, and its own Scheme configuration.  It runs
as a program of its own: a shell may start it with a snapshot of the cards it
placed, and a session may start it with nothing at all, in which case it reads
$XDG_CONFIG_HOME/gagn/settings.scm with (gagn config) and draws the cards
that file describes.")
    (license license:expat)))

gagn
