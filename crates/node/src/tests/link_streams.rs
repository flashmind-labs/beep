use super::*;
use crate::agents::Parts;

#[tokio::test]
async fn only_a_controller_can_read_or_change_mcp_servers() -> Result<()> {
    use beep_proto::node::{
        local_link,
        mcp_servers::{Reply, Request},
    };
    let dir = tempfile::tempdir()?;
    let offers = Offers::local(Parts::default(), Provision::new(dir.path()));
    let peer = iroh::SecretKey::generate().public();
    let node = Node::test(dir.path()).await;
    let protocol = SessionProtocol::McpServers;

    let link = local_link();
    let (_, mut rx) = link.caller;
    let (node_tx, node_rx) = link.node;
    serve_open(
        node_tx,
        node_rx,
        protocol.clone(),
        offers.clone(),
        node.clone(),
        Who::Node {
            peer,
            desktop_here: false,
        },
        false,
    )
    .await?;
    assert!(matches!(
        rx.recv::<Opened>().await?,
        Some(Opened::Refused { .. })
    ));

    let link = local_link();
    let (mut tx, mut rx) = link.caller;
    let (node_tx, node_rx) = link.node;
    let served = tokio::spawn(serve_open(
        node_tx,
        node_rx,
        protocol,
        offers,
        node,
        Who::Everything(peer),
        false,
    ));
    tx.send(&Request::Harnesses).await?;
    assert!(matches!(rx.recv::<Opened>().await?, Some(Opened::Ready {})));
    assert!(matches!(
        rx.recv::<Reply>().await?,
        Some(Reply::Harnesses(_))
    ));
    served.await??;

    Ok(())
}

#[tokio::test]
async fn an_open_shell_of_another_device_ends_when_lending_goes_off() -> Result<()> {
    use beep_proto::node::local_link;
    use iroh::SecretKey;

    let dir = tempfile::tempdir()?;
    let node = Node::test(dir.path()).await;
    let own = node.own.endpoint.id();
    let offers = Offers::default();
    let open = |peer| {
        let link = local_link();
        let (node_tx, node_rx) = link.node;
        let served = tokio::spawn(serve_open(
            node_tx,
            node_rx,
            SessionProtocol::Shell,
            offers.clone(),
            node.clone(),
            Who::Everything(peer),
            false,
        ));

        (link.caller, served)
    };
    let ((_remote_tx, mut remote_rx), remote) = open(SecretKey::generate().public());
    let ((own_tx, mut own_rx), mine) = open(own);
    for rx in [&mut remote_rx, &mut own_rx] {
        assert!(matches!(rx.recv::<Opened>().await?, Some(Opened::Ready {})));
    }

    offers.lend_to_peers(false);

    tokio::time::timeout(std::time::Duration::from_secs(10), remote).await???;
    assert!(!mine.is_finished(), "the user at this machine keeps theirs");
    drop((own_tx, own_rx));
    mine.await??;

    Ok(())
}
