{ config, lib, pkgs, ... }:
let
  cfg = config.services.voxloom.nativeNotebook;
  productionAssets = pkgs.runCommand "voxloom-production-assets" { } ''
    mkdir -p "$out"
    cp ${../../assets/production/studio-theme.flac} "$out/studio-theme.flac"
  '';
  # The deployed image is Open Notebook 1.16.0. Overlay only its matching source.
  upstream = pkgs.fetchFromGitHub {
    owner = "lfnovo";
    repo = "open-notebook";
    rev = "556f25b4ee6b84352105ab22d2cef45077a442db";
    hash = "sha256-0abc4Rm/dmNBPhVHFXzh1owqsthpPFQ7sXcQQTifEb0=";
  };
  # Preserve upstream migration numbering before adding extension fields.
  upstreamMigration29 = pkgs.fetchFromGitHub {
    owner = "lfnovo";
    repo = "open-notebook";
    rev = "c6e5d265ddec1db2958460f6abc0d39758615f8f";
    hash = "sha256-Tqkut7KVBapEeVXRp8lpmftkQ8JnYSLaAzl6V9rBwAc=";
  };
  creator = pkgs.fetchurl {
    url = "https://files.pythonhosted.org/packages/77/54/300b27534a32a6479ffa5d414df30ed825fbc86d83b935f25a24b1fb79ad/podcast_creator-0.13.1-py3-none-any.whl";
    sha256 = "481e76da6088c3316815a0ccba64029004fc2d4445daf8217a700c5d40239d1b";
  };
  overlay = pkgs.runCommand "voxloom-native-notebook-production" { nativeBuildInputs = [ pkgs.python3 ]; } ''
    mkdir -p "$out"
    python3 ${../../tools/open-notebook-production.py} ${upstream} "$out"
    cp ${upstreamMigration29}/open_notebook/database/migrations/29{,_down}.surrealql "$out/open_notebook/database/migrations/"
    python3 -m zipfile -e ${creator} creator
    python3 ${../../tools/podcast-creator-production.py} creator "$out"
    cp ${../../tools/voxloom-notebook-production.py} "$out/open_notebook/voxloom_production.py"
    cp ${../../tools/voxloom-notebook-dialogue.py} "$out/open_notebook/voxloom_dialogue.py"
    cp ${../../tools/audio_mastering.py} "$out/open_notebook/voxloom_audio_mastering.py"
    cp ${../../tools/voxloom-pipeline-trace.py} "$out/open_notebook/voxloom_pipeline_trace.py"
    cp ${../../tools/voxloom-notebook-reset.py} "$out/open_notebook/voxloom_reset.py"
    python3 -m compileall -q "$out"
  '';
  chapterExtractor = pkgs.writeShellScript "voxloom-extract-chapters" ''
    exec ${pkgs.python3}/bin/python3 ${../../tools/extract-epub-chapters.py} "$@"
  '';
  pasteEpub = pkgs.writeShellScript "voxloom-paste-epub" ''
    exec ${pkgs.python3}/bin/python3 ${../../tools/paste-epub.py} "$@"
  '';
  browserPython = pkgs.python3.withPackages (ps: [ ps.selenium ]);
  resetCommand = pkgs.writeShellScript "voxloom-reset-library" ''
    export VOXLOOM_LINKER=${../../tools/bookorbit-link-audiobooks.py}
    export VOXLOOM_IMPORTER=${../../tools/import-linkding-epubs.py}
    export CURL=${lib.getExe pkgs.curl}
    export VOXLOOM_PRODUCTION_TOOLS=${../../tools}
    export PYTHONPATH=${../../tools}
    export VOXLOOM_FFMPEG=${pkgs.ffmpeg}/bin/ffmpeg
    export VOXLOOM_FFPROBE=${pkgs.ffmpeg}/bin/ffprobe
    ${lib.optionalString (config.services.voxloom.fishAudio.enable && config.services.voxloom.fishAudio.qualityCheck) ''
      export VOXLOOM_RESET_VERIFY_URL=http://127.0.0.1:${toString config.services.voxloom.fishAudio.port}/v1/audio/verify
    ''}
    exec ${pkgs.python3}/bin/python3 ${../../tools/reset-library.py} "$@"
  '';
  resetAuth = "/var/lib/${config.services.voxloom.stateDirectoryName}/reset-auth";
  traceDir = "${config.services.voxloom.settings.storage.work_dir or ((config.services.voxloom.settings.storage.data_dir or "/var/lib/${config.services.voxloom.stateDirectoryName}") + "/work")}/.pipeline-traces";
  webResearch = pkgs.writeShellScript "voxloom-web-research" ''
    export VOXLOOM_FIREFOX=${lib.getExe pkgs.firefox}
    export VOXLOOM_GECKODRIVER=${lib.getExe pkgs.geckodriver}
    export VOXLOOM_RENDERER=${../../tools/scrape-linkding-content.py}
    exec ${lib.getExe pkgs.xvfb-run} -a -s "-screen 0 1600x1200x24" \
      ${browserPython}/bin/python3 ${../../tools/research-podcast-web.py} "$@"
  '';
  files = [
    "open_notebook/domain/notebook.py"
    "api/models.py"
    "api/routers/transformations.py"
    "open_notebook/graphs/transformation.py"
    "api/routers/notebooks.py"
    "api/routers/sources.py"
    "open_notebook/database/async_migrate.py"
    "open_notebook/database/migrations/29.surrealql"
    "open_notebook/database/migrations/29_down.surrealql"
    "open_notebook/database/migrations/30.surrealql"
    "open_notebook/database/migrations/30_down.surrealql"
    "open_notebook/database/migrations/31.surrealql"
    "open_notebook/database/migrations/31_down.surrealql"
    "open_notebook/podcasts/models.py"
    "api/podcast_service.py"
    "api/routers/podcasts.py"
    "commands/podcast_commands.py"
    "open_notebook/voxloom_production.py"
    "open_notebook/voxloom_dialogue.py"
    "open_notebook/voxloom_audio_mastering.py"
    "open_notebook/voxloom_pipeline_trace.py"
    "open_notebook/voxloom_reset.py"
  ];
in {
  options.services.voxloom.nativeNotebook = {
    enable = lib.mkEnableOption "native Open Notebook source research and podcast production extensions";
    webResearch = lib.mkEnableOption "independent web evidence for native podcast production";
    containerName = lib.mkOption { type = lib.types.str; default = "voxloom-notebook"; };
    originalCue = lib.mkOption {
      type = lib.types.nullOr lib.types.str;
      default = "${productionAssets}/studio-theme.flac";
      description = "Absolute path to the instrumental cue. Defaults to the bundled original studio theme; null disables music.";
    };
  };
  config = lib.mkIf cfg.enable {
    services.voxloom.settings.extraction.chapter_extractor = toString chapterExtractor;
    services.voxloom.settings.storage.paste_epub_command = toString pasteEpub;
    services.voxloom.settings.storage.reset_command = toString resetCommand;
    services.voxloom.settings.storage.reset_scratch_dir = lib.mkIf config.services.voxloom.ebook2audiobook.enable "${config.services.voxloom.ebook2audiobook.directory}/tmp";
    services.voxloom.settings.notebook_library = lib.mkIf cfg.webResearch {
      web_research_command = toString webResearch;
    };
    systemd.tmpfiles.rules = [ "d ${resetAuth} 0700 ${config.services.voxloom.user} ${config.services.voxloom.group} -" "d ${traceDir} 2770 ${config.services.voxloom.user} ${config.services.voxloom.group} -" ] ++ lib.optional (cfg.originalCue != null && !lib.hasPrefix "${builtins.storeDir}/" cfg.originalCue) "d ${builtins.dirOf cfg.originalCue} 0755 root root -";
    virtualisation.oci-containers.containers.${cfg.containerName} = {
      volumes = (map (file: "${overlay}/${file}:/app/${file}:ro") files) ++ [
        "${overlay}/podcast_creator/nodes.py:/app/.venv/lib/python3.12/site-packages/podcast_creator/nodes.py:ro"
        "${resetAuth}:/app/voxloom-reset-auth:ro"
        "${traceDir}:/app/voxloom-pipeline-traces:rw"
      ] ++ lib.optional (cfg.originalCue != null) "${builtins.dirOf cfg.originalCue}:/app/voxloom-production-assets:ro";
      environment = { VOXLOOM_TRACE_DIR = "/app/voxloom-pipeline-traces"; VOXLOOM_VERIFY_AUDIO = if config.services.voxloom.fishAudio.qualityCheck then "1" else "0"; } // lib.optionalAttrs (cfg.originalCue != null) { VOXLOOM_ORIGINAL_CUE = "/app/voxloom-production-assets/${builtins.baseNameOf cfg.originalCue}"; };
    };
  };
}
