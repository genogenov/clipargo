# Builds offline from the release's vendored source tarball (all crates, test dependencies included).
%bcond check 1

Name:           clipargo
# Packit sets Version from the release tag (.packit.yaml); this value is only used by builds by hand
Version:        0.1.2
Release:        1%{?dist}
Summary:        All-in-one clipboard manager for Linux on Wayland

# clipargo itself: MIT OR Apache-2.0, the rest is the %%cargo_license_summary in the build log
# (workspace-wide, so the test-only crates count too: rustix gives the LLVM-exception term)
License:        (MIT OR Apache-2.0) AND Apache-2.0 AND BSL-1.0 AND IJG AND MIT AND (0BSD OR MIT OR Apache-2.0) AND (Apache-2.0 OR BSD-3-Clause) AND (MIT OR Apache-2.0 OR Zlib) AND (Unlicense OR MIT) AND (Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT)
URL:            https://github.com/genogenov/clipargo
Source0:        %{url}/releases/download/v%{version}/%{name}-%{version}-vendored.tar.xz

BuildRequires:  cargo-rpm-macros >= 26
BuildRequires:  rust >= 1.93
BuildRequires:  pkgconfig(gtk4) >= 4.18
BuildRequires:  pkgconfig(gtk4-layer-shell-0) >= 1.0.4
BuildRequires:  systemd-rpm-macros

Recommends:     %{name}-cli%{?_isa} = %{version}-%{release}

%global _description %{expand:
GTK4 popup, persistent history and command-line tools, with configurable look
and behavior. Auto-paste that works even in terminals. Stores multiple data
formats per copy. IPC protocol for extending it with your own scripts and UI.}

%description %{_description}

This package has the history daemon clipargod with its systemd user service,
and the popup that shows the history.

%package        cli
Summary:        Copy and paste CLI tools for Wayland
License:        MIT OR Apache-2.0

%description    cli %{_description}

This package has the clipargo-copy and clipargo-paste commands. They work
without the rest of clipargo.

%prep
%autosetup -n %{name}-%{version}
%cargo_prep -v vendor

%build
%cargo_build -- --locked -p clipargod -p clipargo-copy -p clipargo-paste -p clipargo-default-gui
%{cargo_license_summary}
%{cargo_license} > LICENSE.dependencies
%{cargo_vendor_manifest}

%install
install -Dpm 0755 -t %{buildroot}%{_bindir} \
    target/rpm/clipargod \
    target/rpm/clipargo-copy \
    target/rpm/clipargo-paste \
    target/rpm/clipargo-default-gui \
    target/rpm/clipargo-default-gui-ctl
install -Dpm 0644 -t %{buildroot}%{_userunitdir} dist/systemd/clipargod.service

%if %{with check}
%check
%cargo_test -- --locked --workspace
%endif

%post
%systemd_user_post clipargod.service

%preun
%systemd_user_preun clipargod.service

%files
%license LICENSE-MIT LICENSE-APACHE LICENSE.dependencies cargo-vendor.txt THIRD-PARTY-LICENSES.txt
%doc README.md
%{_bindir}/clipargod
%{_bindir}/clipargo-default-gui
%{_bindir}/clipargo-default-gui-ctl
%{_userunitdir}/clipargod.service

%files cli
%license LICENSE-MIT LICENSE-APACHE
%doc README.md
%{_bindir}/clipargo-copy
%{_bindir}/clipargo-paste

%changelog
* Wed Dec 09 2026 Geno Genov <ggenov@fedoraproject.org> - 0.1.1-1
- Initial package
