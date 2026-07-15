// Command judy-aws-sdk-oracle checks Judy's empty cleanup response shapes with
// the exact generated Go S3 client pinned in the conformance authority record.
// A Rust test owns server startup and fixture creation; this process is only an
// independent protocol client and never reaches an external AWS endpoint.
package main

import (
	"context"
	"fmt"
	"os"

	"github.com/aws/aws-sdk-go-v2/aws"
	"github.com/aws/aws-sdk-go-v2/credentials"
	"github.com/aws/aws-sdk-go-v2/service/s3"
)

func main() {
	if len(os.Args) != 3 {
		fmt.Fprintln(os.Stderr, "usage: judy-aws-sdk-oracle ENDPOINT BUCKET")
		os.Exit(2)
	}
	endpoint, bucket := os.Args[1], os.Args[2]
	client := s3.NewFromConfig(aws.Config{
		Region:      "us-west-2",
		Credentials: credentials.NewStaticCredentialsProvider("judy", "judy", ""),
	}, func(options *s3.Options) {
		options.BaseEndpoint = aws.String(endpoint)
		options.UsePathStyle = true
	})
	ctx := context.Background()

	versions, err := client.ListObjectVersions(ctx, &s3.ListObjectVersionsInput{
		Bucket: aws.String(bucket),
	})
	must("ListObjectVersions", err)
	if len(versions.Versions) != 0 || len(versions.DeleteMarkers) != 0 || aws.ToBool(versions.IsTruncated) {
		fail("ListObjectVersions returned non-empty or truncated state")
	}

	objects, err := client.ListObjectsV2(ctx, &s3.ListObjectsV2Input{Bucket: aws.String(bucket)})
	must("ListObjectsV2", err)
	if len(objects.Contents) != 0 || aws.ToInt32(objects.KeyCount) != 0 || aws.ToBool(objects.IsTruncated) {
		fail("ListObjectsV2 returned non-empty or truncated state")
	}

	_, err = client.DeleteBucket(ctx, &s3.DeleteBucketInput{Bucket: aws.String(bucket)})
	must("DeleteBucket", err)
	fmt.Println("PASS generated Go S3 client accepted empty listings and DeleteBucket")
}

func must(operation string, err error) {
	if err != nil {
		fail(operation + ": " + err.Error())
	}
}

func fail(message string) {
	fmt.Fprintln(os.Stderr, "FAIL "+message)
	os.Exit(1)
}
