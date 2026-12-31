{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.services.voxloom;
  fish = cfg.fishAudio;
  runtime = fish.directory;
  voices = "${runtime}/fish/voices";
  model = "${runtime}/fish/fish-audio-s2-pro-q8_0.gguf";
  asrModel = "${runtime}/fish/qwen3-asr-0.6b-q8_0.gguf";
  gpu = fish.gpuUuid;
  referenceText = "The morning light filled the room as we opened a new book. Every page offers a chance to discover a different perspective and understand the world a little better.";
  studioReferenceText = "Here's the surprising part. I thought the answer would be obvious, but the evidence changed my mind. Let's slow down and look at one concrete example. Imagine a room full of people approaching the same question in different ways. What would we discover if we listened carefully? That is where the story gets interesting.";
  archive = pkgs.fetchurl {
    url = "https://github.com/ROBERT-MCDOWELL/py-pkg/releases/download/audiocpp/audiocpp-server-linux-x64-cuda12.tar.gz";
    hash = "sha256-9smG8+s3Wa4cpM2q+6vn2r7lxPQkeRSN1ZUM/+IbcYs=";
  };
  package = pkgs.runCommand "voxloom-audiocpp-0.9.9" { } ''
    mkdir -p "$out"
    tar -xzf ${archive} --strip-components=1 -C "$out"
  '';
  environment = pkgs.buildFHSEnv {
    name = "voxloom-fish-runtime";
    targetPkgs =
      p: with p; [
        stdenv.cc.cc.lib
        zlib
        soxr
        libsndfile
        libglvnd
        vulkan-loader
      ];
    runScript = "bash";
  };
  serverConfig =
    port: backend:
    pkgs.writeText "fish-${backend}.json" (
      builtins.toJSON {
        host = "127.0.0.1";
        inherit port backend;
        device = 0;
        threads = 6;
        lazy_load = true;
        max_loaded_models = 1;
        idle_unload_ms = 60000;
        ui = true;
        ui_management = false;
        models = [
          {
            id = "fish_audio_s2_pro";
            family = "fish_audio";
            path = model;
            task = "tts";
            mode = "offline";
          }
        ] ++ lib.optional fish.qualityCheck {
          id = "voxloom_asr";
          family = "qwen3_asr";
          path = asrModel;
          task = "asr";
          mode = "offline";
        };
      }
    );
  server =
    port: backend:
    pkgs.writeShellScript "fish-${backend}" ''
      set -eu
      cd ${package}
      export LD_LIBRARY_PATH=${package}/lib:/run/opengl-driver/lib''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}
      exec ${package}/audiocpp_server --config ${serverConfig port backend}
    '';
  unit = port: backend: {
    description = "Fish Audio S2 Pro (${backend})";
    wantedBy = [ "multi-user.target" ];
    requires = [ "voxloom-fish-prepare.service" ];
    after = [ "voxloom-fish-prepare.service" ];
    environment = {
      HOME = runtime;
      CUDA_VISIBLE_DEVICES = if backend == "cuda" then gpu else "";
    };
    serviceConfig = {
      User = cfg.user;
      Group = cfg.group;
      ExecStart = "${lib.getExe environment} ${server port backend}";
      Restart = "on-failure";
      RestartSec = 10;
    };
  };
in
{
  options.services.voxloom.fishAudio = {
    enable = lib.mkEnableOption "Fish Audio S2 Pro speech synthesis";
    directory = lib.mkOption {
      type = lib.types.str;
      default = cfg.models.directory;
    };
    gpuUuid = lib.mkOption {
      type = lib.types.str;
      description = "NVIDIA GPU UUID for Fish Audio.";
    };
    ollamaQueue = {
      enable = lib.mkEnableOption "shared scheduling of Ollama and Fish GPU inference";
      port = lib.mkOption { type = lib.types.port; default = 11434; };
      backendPort = lib.mkOption { type = lib.types.port; default = 11435; };
      notebookPort = lib.mkOption { type = lib.types.port; default = 11436; };
      notebookContext = lib.mkOption { type = lib.types.ints.positive; default = 32768; };
    };
    nvidiaSmi = lib.mkOption {
      type = lib.types.str;
      description = "Path to nvidia-smi.";
    };
    referenceUrl = lib.mkOption {
      type = lib.types.str;
      default = "http://127.0.0.1:8880/v1/audio/speech";
    };
    referenceServices = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
    };
    port = lib.mkOption {
      type = lib.types.port;
      default = 8890;
    };
    turboPort = lib.mkOption { type = lib.types.port; default = 8893; };
    gpuOnly = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = "Queue speech on the configured GPU and disable CPU synthesis fallback.";
    };
    qualityCheck = lib.mkEnableOption "native Qwen3 ASR verification on the speech GPU";
    gpuMinFreeMiB = lib.mkOption {
      type = lib.types.ints.positive;
      default = 8192;
      description = "Free GPU memory required before loading Fish Audio for synthesis.";
    };
  };
  config = lib.mkIf (cfg.enable && fish.enable) {
    services.voxloom.settings.storage.turbo_api_key.file = lib.mkIf (cfg.credentials ? openrouter-key) "/run/credentials/voxloom.service/openrouter-key";
    assertions = [
      {
        assertion = lib.elem "fish-audio-research-license" cfg.models.acceptedLicences;
        message = "Fish Audio S2 Pro requires acceptance of the fish-audio-research-license.";
      }
      {
        assertion = !fish.ollamaQueue.enable || fish.gpuOnly;
        message = "Shared Ollama scheduling requires the GPU-only Fish router.";
      }
    ];
    systemd.tmpfiles.rules = [ "d ${runtime} 0750 ${cfg.user} ${cfg.group} -" ];
    systemd.services.voxloom = {
      requires = [ "voxloom-fish-prepare.service" ];
      wants = [ "voxloom-fish-router.service" ] ++ lib.optional fish.ollamaQueue.enable "voxloom-ollama-queue.service";
      after = [
        "voxloom-fish-prepare.service"
        "voxloom-fish-router.service"
      ] ++ lib.optional fish.ollamaQueue.enable "voxloom-ollama-queue.service";
    };
    systemd.services.voxloom-fish-prepare = {
      description = "Prepare Fish Audio model and synthetic reference voices";
      wants = [ "network-online.target" ] ++ fish.referenceServices;
      after = [ "network-online.target" ] ++ fish.referenceServices;
      unitConfig.RequiresMountsFor = runtime;
      path = [
        pkgs.curl
        pkgs.coreutils
        pkgs.jq
        pkgs.ffmpeg
      ];
      serviceConfig = {
        Type = "oneshot";
        RemainAfterExit = true;
        User = cfg.user;
        Group = cfg.group;
        TimeoutStartSec = "4h";
      };
      script = ''
        set -euo pipefail
        mkdir -p "$(dirname ${model})" ${voices}
        checksum=4f051347079cfb61f9ef2996f67057229e486fefce31374721b5690940dfc34a
        if ! printf '%s  %s\n' "$checksum" ${model} | sha256sum --check --status; then
          curl --fail --location --retry 5 --continue-at - --output ${model}.partial \
            https://huggingface.co/audio-cpp/audio.cpp-gguf/resolve/6f45df32f8fb283e4cfce3d3e1cb7688986fcbe6/Fish-Audio-S2-Pro-GGUF/fish-audio-s2-pro-q8_0.gguf
          if ! printf '%s  %s\n' "$checksum" ${model}.partial | sha256sum --check --status; then
            rm -f ${model}.partial
            exit 1
          fi
          mv ${model}.partial ${model}
        fi
        ${lib.optionalString fish.qualityCheck ''
          asr_checksum=5c53bbb9a6b2ade85c16c290c560658ca18b78a23c323378528f1f945683fcbe
          if ! printf '%s  %s\n' "$asr_checksum" ${asrModel} | sha256sum --check --status; then
            curl --fail --location --retry 5 --continue-at - --output ${asrModel}.partial \
              https://huggingface.co/audio-cpp/audio.cpp-gguf/resolve/b0cc520b36ebcf0434a97184224a670677379895/Qwen3-ASR-0.6B-GGUF/qwen3-asr-0.6b-q8_0.gguf
            printf '%s  %s\n' "$asr_checksum" ${asrModel}.partial | sha256sum --check --status
            mv ${asrModel}.partial ${asrModel}
          fi
        ''}
        for voice in af_heart am_michael studio_host_a studio_host_b studio_narrator; do
          source_voice="$voice"
          reference_text=${lib.escapeShellArg referenceText}
          case "$voice" in
            studio_host_a) source_voice=af_bella ;;
            studio_host_b) source_voice=am_puck ;;
            studio_narrator) source_voice=bf_emma ;;
          esac
          case "$voice" in
            studio_*) reference_text=${lib.escapeShellArg studioReferenceText} ;;
          esac
          if ! ffprobe -v error "${voices}/$voice.wav" >/dev/null 2>&1; then
            jq -n --arg voice "$source_voice" --arg input "$reference_text" \
              '{model:"kokoro",voice:$voice,input:$input,response_format:"wav"}' |
              curl --fail --retry 20 --retry-all-errors --retry-delay 10 --max-time 300 \
                -H 'Content-Type: application/json' --data-binary @- \
                ${lib.escapeShellArg fish.referenceUrl} -o "${voices}/$voice.partial.wav"
            ffprobe -v error "${voices}/$voice.partial.wav"
            mv "${voices}/$voice.partial.wav" "${voices}/$voice.wav"
          fi
          # Kokoro streams WAV with an unknown RIFF data length. audio.cpp
          # requires a complete PCM WAV header, even for existing references.
          if [ ! -e "${voices}/$voice.pcm-v1" ]; then
            ffmpeg -nostdin -v error -y -i "${voices}/$voice.wav" \
              -ac 1 -ar 24000 -c:a pcm_s16le "${voices}/$voice.normalized.wav"
            ffprobe -v error "${voices}/$voice.normalized.wav"
            mv "${voices}/$voice.normalized.wav" "${voices}/$voice.wav"
            touch "${voices}/$voice.pcm-v1"
          fi
        done
      '';
    };
    systemd.services.voxloom-fish-gpu = unit (fish.port + 1) "cuda";
    systemd.services.voxloom-fish-cpu = lib.mkIf (!fish.gpuOnly) (unit (fish.port + 2) "cpu");
    systemd.services.voxloom-fish-router = {
      description = "Fish Audio speech routing";
      wantedBy = [ "multi-user.target" ];
      requires = [ "voxloom-fish-prepare.service" ];
      wants = [ "voxloom-fish-gpu.service" ] ++ lib.optional (!fish.gpuOnly) "voxloom-fish-cpu.service";
      after = [
        "voxloom-fish-prepare.service"
        "voxloom-fish-gpu.service"
      ] ++ lib.optional (!fish.gpuOnly) "voxloom-fish-cpu.service";
      environment = {
        NVIDIA_SMI = fish.nvidiaSmi;
        FISH_GPU_UUID = gpu;
        FISH_PORT = toString fish.port;
        FISH_GPU_ONLY = if fish.gpuOnly then "1" else "0";
        FISH_GPU_MIN_FREE_MIB = toString fish.gpuMinFreeMiB;
        FISH_QUALITY_CHECK = if fish.qualityCheck then "1" else "0";
        FISH_GPU_LOCK = "${runtime}/fish-gpu.lock";
        FFMPEG = "${pkgs.ffmpeg}/bin/ffmpeg";
        FISH_VOICES = voices;
        FISH_REFERENCE_TEXT = referenceText;
        FISH_STUDIO_REFERENCE_TEXT = studioReferenceText;
      } // lib.optionalAttrs fish.ollamaQueue.enable {
        OLLAMA_BACKEND_PORT = toString fish.ollamaQueue.backendPort;
      } // lib.optionalAttrs (cfg.credentials ? openrouter-key) {
        FISH_TURBO_PORT = toString fish.turboPort;
        VOXLOOM_WORK_ROOT = cfg.settings.storage.work_dir or "/var/lib/${cfg.stateDirectoryName}/work";
      };
      serviceConfig = {
        User = cfg.user;
        Group = cfg.group;
        ExecStart = "${pkgs.python3}/bin/python3 ${./fish-proxy.py}";
        LoadCredential = lib.optional (cfg.credentials ? openrouter-key) "openrouter-key:${cfg.credentials.openrouter-key}";
        Restart = "on-failure";
        RestartSec = 5;
      };
    };
    services.ollama = lib.mkIf fish.ollamaQueue.enable {
      host = lib.mkForce "127.0.0.1";
      port = lib.mkForce fish.ollamaQueue.backendPort;
    };
    systemd.services.voxloom-ollama-queue = lib.mkIf fish.ollamaQueue.enable {
      description = "Shared Ollama and Fish inference queue";
      wantedBy = [ "multi-user.target" ];
      requires = [ "ollama.service" "voxloom-fish-prepare.service" ];
      after = [ "ollama.service" "voxloom-fish-prepare.service" ];
      environment = {
        OLLAMA_BACKEND_PORT = toString fish.ollamaQueue.backendPort;
        OLLAMA_QUEUE_PORT = toString fish.ollamaQueue.port;
        OLLAMA_NOTEBOOK_PORT = toString fish.ollamaQueue.notebookPort;
        OLLAMA_NOTEBOOK_CONTEXT = toString fish.ollamaQueue.notebookContext;
        FISH_BACKEND_PORT = toString (fish.port + 1);
        FISH_GPU_LOCK = "${runtime}/fish-gpu.lock";
      };
      serviceConfig = {
        User = cfg.user;
        Group = cfg.group;
        ExecStart = "${pkgs.python3}/bin/python3 ${./ollama-queue.py}";
        Restart = "on-failure";
        RestartSec = 5;
      };
    };
  };
}
