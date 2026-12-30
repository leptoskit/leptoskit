---
"leptoskit_cloud_platform": patch
---

# Set a node up while a build worker runs on it

`leptoskit-cloud-platform update` changes how many ids a build worker gets, and Kubernetes didn't start again on a node where one with the old number was running. The update now keeps new pods off a node while it sets it up, and stops that build worker first; it comes back with the new number when the node opens again. The setup script itself stops before it touches Kubernetes when such a pod is still there.

A setup that fails also undoes itself completely now: the `kubelet` user it made and the copy k3s keeps of the kubelet's settings go too, and without that Kubernetes stayed down.
