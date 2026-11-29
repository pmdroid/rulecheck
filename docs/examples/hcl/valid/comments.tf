resource "storage_bucket" "logs" {
  # acl = "public-read"
  // acl = "public-read-write"
  /*
  acl = "public-read"
  */
  acl = /* inline */ "private" # trailing
}
