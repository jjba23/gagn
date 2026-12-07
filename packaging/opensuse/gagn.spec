#
# spec file for package gagn
#
# Copyright (c) 2026 SUSE LLC and contributors
#
# All modifications and additions to the file contributed by third parties
# remain the property of their copyright owners, unless otherwise agreed
# upon. The license for this file, and modifications and additions to the
# file, is the same license as for the pristine package itself (unless the
# license for the pristine package is not an Open Source License, in which
# case the license is the MIT License). An "Open Source License" is a
# license that conforms to the Open Source Definition (Version 1.9)
# published by the Open Source Initiative.

# Please submit bugfixes or comments via http://bugs.opensuse.org/
#

Name:           gagn
Version:        0.7.3
Release:        0
Summary:        Floating desktop widget cards in Rust, GTK4 and GNU Guile Scheme
License:        MIT
URL:            https://github.com/jjba23/gagn
Source0:        %{name}-%{version}.tar.gz
BuildRequires:  cargo
BuildRequires:  gcc
BuildRequires:  pkgconfig
BuildRequires:  pkgconfig(glib-2.0)
BuildRequires:  pkgconfig(gtk4)
BuildRequires:  pkgconfig(gtk4-layer-shell-0)
BuildRequires:  pkgconfig(guile-3.0)
BuildRequires:  rust
# The shared libraries are rpm's to name: its ELF dependency generator
# writes the soname requires, and the package that provides one is called
# libgtk-4-1 on openSUSE and gtk4 on Fedora.  The two here are the
# runtime pieces that carry no soname.
Requires:       guile
Requires:       hicolor-icon-theme

%description
gagn places widget cards on the desktop: a clock, a calendar, processor and
memory load, a battery, a media player, a weather card and more, each one a
small layer-shell surface of its own.

The cards, their placement and their refresh cadence are described in a GNU
Guile Scheme settings file that gagn evaluates itself with libguile, and the
theme is a second Scheme module.  It is a program, not a shell plugin: no
daemon, no snapshot writer and no socket are needed for the cards to appear.

%prep
%autosetup

%build
# rpm 4.20 and later extract into a per-package build directory and leave
# the working directory there; older versions leave it one level above.
[ -d %{name}-%{version} ] && cd %{name}-%{version} || true

# `cargo build' fetches crates.io, which an OBS build cannot reach: vendor the
# registry (the cargo_vendor service, or cargo vendor plus a .cargo/config.toml
# source replacement) and add --offline to this command and to %check.
cargo build --release --locked --bin gagn

%check
# rpm 4.20 and later extract into a per-package build directory and leave
# the working directory there; older versions leave it one level above.
[ -d %{name}-%{version} ] && cd %{name}-%{version} || true

# The tests find the source tree's scheme/ through the debug build's
# manifest directory; spell the path out for Guile as well, so the check
# does not depend on which profile the test binary was built with.
export GUILE_LOAD_PATH="$PWD/scheme${GUILE_LOAD_PATH:+:$GUILE_LOAD_PATH}"
cargo test --locked

%install
# rpm 4.20 and later extract into a per-package build directory and leave
# the working directory there; older versions leave it one level above.
[ -d %{name}-%{version} ] && cd %{name}-%{version} || true

# One installer for every recipe: scripts/install.sh stages the binary, both
# Scheme modules, the card documentation, the README, the NEWS, the banner and
# the licence.
scripts/install.sh --prefix /usr --destdir %{buildroot} --no-build

%files
%license %{_datadir}/licenses/%{name}/LICENSE
%{_datadir}/doc/%{name}
%{_bindir}/gagn
%dir %{_datadir}/guile
%dir %{_datadir}/guile/site
%dir %{_datadir}/guile/site/3.0
%{_datadir}/guile/site/3.0/gagn

%changelog
* Mon Dec 07 2026 Josep Bigorra <jjbigorra@gmail.com> - 0.7.3
- Pin Guix master.
* Wed Dec 02 2026 Josep Bigorra <jjbigorra@gmail.com> - 0.7.2
- Builds against Guix master at ecbebf72; nothing else changed.
* Tue Dec 01 2026 Josep Bigorra <jjbigorra@gmail.com> - 0.7.1
- New upstream release: the README is the front door now
- Reorganised around the first five seconds, with a real animated demo, an
  install chooser, six recipes, an FAQ and an "if nothing appears" fallback
- The installer and the Nix and Guix packages install docs/demo.gif
- No runtime code changed

* Tue Dec 01 2026 Josep Bigorra <jjbigorra@gmail.com> - 0.7.0
- New upstream release: cards you can press
- Pomodoro (Start/Pause, Skip, Reset; focus, short and long breaks), Actions (a
  grid of Label=command buttons) and Storage (mount usage bars from statvfs)
- Photos gain previous/play/next controls and Reminders a Clear done button
- A drag snaps flush to monitor edges within 16 px; double-clicking the grip
  sends a card back to its configured place
- The catalogue is nineteen kinds, with --check learning the new options

* Tue Dec 01 2026 Josep Bigorra <jjbigorra@gmail.com> - 0.6.1
- New upstream release: rounded corners that stay round
- Photos and media artwork are clipped to their radius, and a card's content is
  clipped to the card's radius too
- The window behind a card is cleared by a scoped id selector, background image
  and CSD shadow included, so no theme can paint a rectangle behind the pane
- README: the compositor's blur and shadow rectangle, and how to round it

* Mon Nov 30 2026 Josep Bigorra <jjbigorra@gmail.com> - 0.6.0
- New upstream release: the widget catalogue, stable ids, per-widget control
  and placement validation
- A finished default card material, per-kind header accents and a README
  screenshot
- Fixes for light GTK themes, transparent rounded corners, missing header
  symbols and open Markdown task boxes
* Mon Nov 30 2026 Josep Bigorra <jjbigorra@gmail.com> - 0.5.4
- New upstream release: the badges are the crystal-glass set of ggg 2.4.0, so
  only the badge copies changed; no runtime code changed
* Sun Nov 29 2026 Josep Bigorra <jjbigorra@gmail.com> - 0.5.3
- New upstream release: the container harness builds and installs the package
  on Void Linux with xbps-src, and checks the Debian package harder
* Sun Nov 29 2026 Josep Bigorra <jjbigorra@gmail.com> - 0.5.2
- New upstream release: the packaging fixes the container runs turned up
- Find the source directory on rpm 4.20 and later, and give %check the source
  tree's scheme/ directory
- Name no libraries here: rpm's ELF generator writes the soname requires
* Sun Nov 29 2026 Josep Bigorra <jjbigorra@gmail.com> - 0.5.1
- New upstream release: packaging for six distributions
- packaging/ carries the debhelper source package, the xbps-src template, the
  PKGBUILD and this spec, and all four stage the tree scripts/install.sh
  produces
- scripts/distro-build.sh builds each recipe in its distribution's container
* Sun Nov 29 2026 Josep Bigorra <jjbigorra@gmail.com> - 0.5.0
- Initial package: the cards, the (gagn config) settings language and the
  (gagn theme) module, staged by scripts/install.sh
