`scripts/fetch-lutron-lap.sh` puts Lutron's published pairing credential here
(`lap-cert.pem`, `lap-key.pem`, `lutron-root-ca.pem`). Without it the plugin
builds with a placeholder, which works against the test fake but not a real
Smart Bridge (pairing fails with a message telling you to run the script).
