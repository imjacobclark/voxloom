{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.services.voxloom;
  audio = cfg.ebook2audiobook;
  fish = cfg.fishAudio;
  source = pkgs.applyPatches {
    name = "ebook2audiobook-narration-source";
    src = audio.source;
    patches = [ ./narration.patch ];
  };
  ebook = lib.getExe (
    pkgs.callPackage (audio.source + "/nix/package.nix") {
      fetchFromGitHub = _: source;
    }
  );
  gpuOrder = pkgs.writeShellScript "voxloom-audiobook-gpus" ''
    ${pkgs.coreutils}/bin/timeout 10 ${audio.nvidiaSmi} --query-gpu=uuid,memory.free --format=csv,noheader,nounits |
      ${pkgs.gawk}/bin/awk -F, -v min="$1" '$2 >= min' |
      ${pkgs.coreutils}/bin/sort -t, -k2nr | ${pkgs.coreutils}/bin/cut -d, -f1
  '';
  engineArgs =
    if fish.enable then
      "--tts_engine fish_audio --voice ${lib.escapeShellArg "${fish.directory}/fish/voices/af_heart.wav"}"
    else
      "--tts_engine kokoro_tts";
  command = pkgs.writeShellScript "voxloom-audiobook" ''
    set -eu
    export E2A_HOME=${lib.escapeShellArg audio.directory}
    export DO_NOT_TRACK=1
    output="$2"
    ${lib.optionalString fish.enable ''
      # Reuse the pinned GGUF when the upstream bootstrap has installed its app.
      if [ -f "$E2A_HOME/VERSION.txt" ]; then
        cache="$E2A_HOME/models/tts/audiocpp/audio-cpp--audio.cpp-gguf/Fish-Audio-S2-Pro-GGUF"
        mkdir -p "$cache"
        if [ ! -e "$cache/fish-audio-s2-pro-q8_0.gguf" ]; then
          ln ${lib.escapeShellArg "${fish.directory}/fish/fish-audio-s2-pro-q8_0.gguf"} "$cache/fish-audio-s2-pro-q8_0.gguf" || cp ${lib.escapeShellArg "${fish.directory}/fish/fish-audio-s2-pro-q8_0.gguf"} "$cache/fish-audio-s2-pro-q8_0.gguf"
        fi
      fi
      for i in $(${pkgs.coreutils}/bin/seq 1 13); do
        [ -n "$(${gpuOrder} 8192)" ] && break
        sleep 5
      done
    ''}
    for gpu in $(${gpuOrder} ${if fish.enable then "8192" else "0"}); do
      attempt=$(${pkgs.coreutils}/bin/mktemp -d "$output/gpu.XXXXXX")
      if CUDA_VISIBLE_DEVICES="$gpu" ${ebook} --headless --ebook "$1" --language "$3" ${engineArgs} --device CUDA --output_dir "$attempt" --output_format m4b &&
        [ -n "$(${pkgs.findutils}/bin/find "$attempt" -type f -name '*.m4b' -print -quit)" ]; then
        exit 0
      fi
      ${pkgs.coreutils}/bin/rm -rf -- "$attempt"
    done
    exec env CUDA_VISIBLE_DEVICES="" ${ebook} --headless --ebook "$1" --language "$3" ${engineArgs} --device CPU --output_dir "$output" --output_format m4b
  '';
in
{
  options.services.voxloom.ebook2audiobook = {
    enable = lib.mkEnableOption "ebook2audiobook generation with GPU and CPU fallback";
    source = lib.mkOption {
      type = lib.types.path;
      description = "Pinned ebook2audiobook source tree.";
    };
    directory = lib.mkOption {
      type = lib.types.str;
      default = "${cfg.models.directory}/ebook2audiobook";
    };
    nvidiaSmi = lib.mkOption {
      type = lib.types.str;
      default = "nvidia-smi";
    };
  };
  config = lib.mkIf (cfg.enable && audio.enable) {
    services.voxloom.settings.generators.audiobook = {
      command = {
        program = toString command;
        args = [
          "{input}"
          "{output_dir}"
          "{language3}"
        ];
        timeout_secs = 172800;
      };
      ffprobe = "${pkgs.ffmpeg}/bin/ffprobe";
    };
    systemd.services.voxloom.serviceConfig = {
      RestrictNamespaces = lib.mkForce false;
      PrivateUsers = lib.mkForce false;
      ProcSubset = lib.mkForce "all";
      SystemCallFilter = lib.mkForce [ ];
    };
  };
}
