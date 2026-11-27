# Release builds are distributed without separate debug packages.
%global debug_package %{nil}

Name:           cformat
Version:        0.1.0
Release:        10%{?dist}
Summary:        Opt-in, source-preserving formatter for C
# The repository does not currently declare a project license.
License:        Unspecified
Source0:        %{name}-%{version}.tar.gz

BuildRequires:  cargo >= 1.90
BuildRequires:  rust >= 1.90
BuildRequires:  gcc

%description
CFormat formats C source using explicitly selected rules. It supports
.clang-format configuration, recursive directory processing, unified diffs,
and built-in recognition of common Linux kernel loop macros.

%prep
%autosetup

%build
export CARGO_TARGET_DIR="$PWD/target"
cargo build --frozen --release --jobs "%{_smp_build_ncpus}"

%install
install -Dpm 0755 target/release/cformat "%{buildroot}%{_bindir}/cformat"

%check
export CARGO_TARGET_DIR="$PWD/target"
cargo test --frozen --all-targets --jobs "%{_smp_build_ncpus}"
binary="%{buildroot}%{_bindir}/cformat"
test "$("$binary" --version)" = "%{name} %{version}"
"$binary" --validate-config -c .clang-format

%files
%{_bindir}/cformat
%doc README.md docs .clang-format
