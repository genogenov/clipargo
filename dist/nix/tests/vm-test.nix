# One NixOS VM: a user logs in on tty1 into a headless sway, clipargod starts with the graphical
# session, then copy -> paste, the copy is recorded, and the configuration file was read.
{ pkgs, clipargo }:

pkgs.testers.runNixOSTest {
  name = "clipargo";

  nodes.machine = {
    # the README's NixOS setup, plus the user's `systemctl --user enable clipargod`
    environment.systemPackages = [ clipargo ];
    systemd.packages = [ clipargo ];
    systemd.user.services.clipargod.wantedBy = [ "graphical-session.target" ];
    environment.etc."xdg/clipargo/config.toml".text = ''
      [history]
      restore_on_clear = false
    '';

    users.users.alice = {
      isNormalUser = true;
      uid = 1000;
    };
    services.getty.autologinUser = "alice";
    programs.sway.enable = true;
    environment.loginShellInit = ''
      if [ "$(tty)" = /dev/tty1 ]; then
        WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1 exec sway
      fi
    '';
  };

  testScript = ''
    def alice(cmd):
        return f"su - alice -c 'XDG_RUNTIME_DIR=/run/user/1000 WAYLAND_DISPLAY=wayland-1 {cmd}'"

    machine.wait_for_unit("multi-user.target")
    machine.wait_for_file("/run/user/1000/wayland-1")

    with subtest("clipargod starts with the graphical session"):
        machine.wait_until_succeeds("systemctl --user -M alice@ is-active clipargod.service", timeout=60)
        machine.succeed("systemctl --user -M alice@ show -p ExecMainPID clipargod.service | grep -v '=0$'")

    with subtest("copy -> paste round trip"):
        machine.succeed(alice("clipargo-copy clipargo-nix-test"))
        out = machine.succeed(alice("clipargo-paste"))
        assert out == "clipargo-nix-test", f"pasted {out!r}"

    with subtest("the copy is recorded in the history"):
        machine.wait_until_succeeds("grep -rqa clipargo-nix-test /home/alice/.local/state/clipargo", timeout=30)

    with subtest("the configuration is read: restore_on_clear = false leaves the clipboard empty"):
        machine.succeed(alice("pkill -x clipargo-copy"))
        machine.wait_until_fails(alice("clipargo-paste"), timeout=30)
        machine.sleep(3)
        machine.fail(alice("clipargo-paste"))
        machine.succeed("systemctl --user -M alice@ is-active clipargod.service")
  '';
}
