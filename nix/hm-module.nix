# Home-manager module for Ghostwriter speech-to-text
#
# Provides a systemd user service for autostart.
# Usage: imports = [ ghostwriter.homeManagerModules.default ];
#        services.ghostwriter.enable = true;
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.services.ghostwriter;
in
{
  options.services.ghostwriter = {
    enable = lib.mkEnableOption "Ghostwriter speech-to-text user service";

    package = lib.mkOption {
      type = lib.types.package;
      defaultText = lib.literalExpression "ghostwriter.packages.\${system}.ghostwriter";
      description = "The Ghostwriter package to use.";
    };
  };

  config = lib.mkIf cfg.enable {
    systemd.user.services.ghostwriter = {
      Unit = {
        Description = "Ghostwriter speech-to-text";
        After = [ "graphical-session.target" ];
        PartOf = [ "graphical-session.target" ];
      };
      Service = {
        ExecStart = "${cfg.package}/bin/ghostwriter";
        Restart = "on-failure";
        RestartSec = 5;
      };
      Install.WantedBy = [ "graphical-session.target" ];
    };
  };
}
