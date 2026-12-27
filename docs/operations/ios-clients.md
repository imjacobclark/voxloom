# Consuming on iOS

Voxloom publishes to Audiobookshelf; iOS playback is Audiobookshelf's job.

* **Audiobooks:** the official Audiobookshelf iOS app, or any compatible third-party client, connected to your server URL.
* **Podcasts:** subscribe from any podcast app using the RSS feed Audiobookshelf creates for the published podcast (enable the feed in the item's settings).
* **Reachability:** your phone must reach Audiobookshelf over HTTPS through whatever you choose (reverse proxy, VPN, Tailscale, …). None is required by Voxloom.

Acceptance criterion 5 (iOS consumption) therefore depends on a deployment and is verified manually, not in CI.
