resource "server" "app" {
  network = { name = "a" }
  network {
    name = "b"
  }
}
