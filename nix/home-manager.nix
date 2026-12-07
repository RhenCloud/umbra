{
  config,
  lib,
  ...
}:
with lib;
let
  cfg = config.programs.umbra;
in
{
  options.programs.umbra = {
    enable = mkEnableOption "umbra, a state-driven plugin daemon for the Umbriel compositor";

    package = mkOption {
      type = types.package;
      description = "The umbra package to use.";
    };
  };

  config = mkIf cfg.enable {
    home.packages = [ cfg.package ];

    systemd.user.services.umbra = {
      Unit = {
        Description = "umbra daemon";
        After = [ "graphical-session.target" ];
        PartOf = [ "graphical-session.target" ];
        ConditionEnvironment = [ "XDG_CURRENT_DESKTOP=umbriel" ];
      };
      Service = {
        ExecStart = "${cfg.package}/bin/umbra daemon";
        Restart = "on-failure";
      };
      Install = {
        WantedBy = [ "graphical-session.target" ];
      };
    };
  };
}
