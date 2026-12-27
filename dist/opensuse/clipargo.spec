#
# spec file for package clipargo
#
# Builds offline from the release's vendored source tarball (all crates, test dependencies included).

Name:           clipargo
# OBS sets Version from the newest release tag; this value is only used by builds by hand
Version:        0.1.2
Release:        0
Summary:        All-in-one clipboard manager for Linux on Wayland
# clipargo itself: MIT OR Apache-2.0, the rest are the crates built into the binaries
License:        (MIT OR Apache-2.0) AND Apache-2.0 AND BSL-1.0 AND IJG AND MIT AND (0BSD OR MIT OR Apache-2.0) AND (Apache-2.0 OR BSD-3-Clause) AND (MIT OR Apache-2.0 OR Zlib) AND (Unlicense OR MIT)
URL:            https://github.com/genogenov/clipargo
Source0:        %{url}/releases/download/v%{version}/%{name}-%{version}-vendored.tar.xz
BuildRequires:  cargo >= 1.93
BuildRequires:  cargo-packaging
BuildRequires:  pkgconfig
BuildRequires:  rust >= 1.93
BuildRequires:  systemd-rpm-macros
BuildRequires:  pkgconfig(gtk4) >= 4.18
BuildRequires:  pkgconfig(gtk4-layer-shell-0) >= 1.0.4
Recommends:     %{name}-cli = %{version}

%description
GTK4 popup, persistent history and command-line tools, with configurable look
and behavior. Auto-paste that works even in terminals. Stores multiple data
formats per copy. IPC protocol for extending it with your own scripts and UI.

This package has the history daemon clipargod with its systemd user service,
and the popup that shows the history.

%package        cli
Summary:        Copy and paste CLI tools for Wayland
License:        MIT OR Apache-2.0

%description    cli
GTK4 popup, persistent history and command-line tools, with configurable look
and behavior. Auto-paste that works even in terminals. Stores multiple data
formats per copy. IPC protocol for extending it with your own scripts and UI.

This package has the clipargo-copy and clipargo-paste commands. They work
without the rest of clipargo.

%prep
%autosetup

%build
%{cargo_build} --locked -p clipargod -p clipargo-copy -p clipargo-paste -p clipargo-default-gui

%install
install -Dpm 0755 -t %{buildroot}%{_bindir} \
    target/release/clipargod \
    target/release/clipargo-copy \
    target/release/clipargo-paste \
    target/release/clipargo-default-gui \
    target/release/clipargo-default-gui-ctl
install -Dpm 0644 -t %{buildroot}%{_userunitdir} dist/systemd/clipargod.service

%check
%{cargo_test} --locked --workspace

%pre
%systemd_user_pre clipargod.service

%post
%systemd_user_post clipargod.service

%preun
%systemd_user_preun clipargod.service

%postun
%systemd_user_postun clipargod.service

%files
%license LICENSE-MIT LICENSE-APACHE THIRD-PARTY-LICENSES.txt
%doc README.md
%{_bindir}/clipargod
%{_bindir}/clipargo-default-gui
%{_bindir}/clipargo-default-gui-ctl
%{_userunitdir}/clipargod.service

%files cli
%license LICENSE-MIT LICENSE-APACHE THIRD-PARTY-LICENSES.txt
%doc README.md
%{_bindir}/clipargo-copy
%{_bindir}/clipargo-paste

%changelog
